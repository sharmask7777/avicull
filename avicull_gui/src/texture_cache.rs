//! Bounded LRU RGBA texture cache with viewport-generation cancellation.
//!
//! Fetches raw encoded preview bytes exclusively via
//! [`avicull::catalog::previews::resolve_preview_bytes`] and never opens archive files directly.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use avicull::catalog::previews::{resolve_preview_bytes, PreviewBytesResult};
use avicull::catalog::service::CatalogRow;
use gpui::RenderImage;

/// Default memory budget for grid thumbnail textures (256 MiB).
pub const DEFAULT_GRID_BUDGET_BYTES: usize = 256 * 1024 * 1024;
/// Default memory budget for loupe/detail textures (128 MiB).
pub const DEFAULT_LOUPE_BUDGET_BYTES: usize = 128 * 1024 * 1024;
/// Default fixed decode worker count (kept inside 2–4 threads).
pub const DEFAULT_DECODE_WORKERS: usize = 3;
/// Maximum number of missing/evicted/undecodable keys retained in the negative cache.
pub const DEFAULT_NEGATIVE_CACHE_LIMIT: usize = 2048;
/// Maximum image dimension allowed when decoding preview bytes.
const MAX_DECODE_DIMENSION: u32 = 8192;
/// Maximum pixel buffer allocation allowed when decoding preview bytes (128 MiB).
const MAX_DECODE_ALLOC_BYTES: u64 = 128 * 1024 * 1024;

/// Decoded image stored in the bounded LRU cache.
#[derive(Debug, Clone)]
pub struct CachedImage {
    /// Image width in pixels.
    pub width: u32,
    /// Image height in pixels.
    pub height: u32,
    /// Resident pixel buffer size in bytes (`width * height * 4` for BGRA frame).
    byte_size: usize,
    /// Pre-swizzled BGRA GPUI render image built once on decode to avoid per-frame copies.
    pub render_image: Arc<RenderImage>,
    /// Source encoded MIME type reported by [`resolve_preview_bytes`].
    pub mime: &'static str,
}

impl PartialEq for CachedImage {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.byte_size == other.byte_size
            && self.mime == other.mime
    }
}

impl Eq for CachedImage {}

impl CachedImage {
    /// Constructs a cached image from pre-decoded RGBA bytes, swizzling in-place into the BGRA
    /// [`RenderImage`] and dropping the redundant RGBA buffer.
    #[must_use]
    pub fn from_rgba(width: u32, height: u32, mut rgba: Vec<u8>, mime: &'static str) -> Self {
        let byte_size = rgba.len();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let buf = image::RgbaImage::from_raw(width, height, rgba)
            .unwrap_or_else(|| image::RgbaImage::new(1, 1));
        let render_image = Arc::new(RenderImage::new(vec![image::Frame::new(buf)]));
        Self {
            width,
            height,
            byte_size,
            render_image,
            mime,
        }
    }

    /// Returns the resident pixel buffer size in bytes.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.byte_size
    }
}

/// Runtime snapshot of [`TextureCache`] occupancy and eviction/cancellation counters.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    /// Number of decoded images currently retained.
    pub entry_count: usize,
    /// Total pixel bytes currently retained.
    pub bytes_used: usize,
    /// Total number of LRU evictions performed.
    pub evicted_count: u64,
    /// Total number of decode requests cancelled due to stale viewport generations.
    pub cancelled_count: u64,
    /// Number of keys currently suppressed in the bounded negative cache.
    pub negative_count: usize,
}

struct LruEntry {
    image: Arc<CachedImage>,
    bytes: usize,
    last_access: u64,
}

struct LruStore {
    budget_bytes: usize,
    bytes_used: usize,
    next_seq: u64,
    evicted_count: u64,
    entries: HashMap<String, LruEntry>,
    order: BTreeMap<u64, String>,
}

impl LruStore {
    fn new(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            bytes_used: 0,
            next_seq: 0,
            evicted_count: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn touch_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1);
        self.next_seq
    }

    fn get(&mut self, key: &str) -> Option<Arc<CachedImage>> {
        let new_seq = self.touch_seq();
        let entry = self.entries.get_mut(key)?;
        let old_seq = entry.last_access;
        entry.last_access = new_seq;
        let image = Arc::clone(&entry.image);
        self.order.remove(&old_seq);
        self.order.insert(new_seq, key.to_string());
        Some(image)
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    fn insert(&mut self, key: String, image: Arc<CachedImage>) -> bool {
        let item_bytes = image.byte_size();
        if item_bytes > self.budget_bytes {
            return false;
        }

        // Replace existing entry without counting it as an LRU eviction.
        if let Some(prev) = self.entries.remove(&key) {
            self.order.remove(&prev.last_access);
            self.bytes_used = self.bytes_used.saturating_sub(prev.bytes);
        }

        while self.bytes_used.saturating_add(item_bytes) > self.budget_bytes {
            let Some((_, oldest_key)) = self.order.pop_first() else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest_key) {
                self.bytes_used = self.bytes_used.saturating_sub(evicted.bytes);
                self.evicted_count = self.evicted_count.saturating_add(1);
            }
        }

        let seq = self.touch_seq();
        self.order.insert(seq, key.clone());
        self.entries.insert(
            key,
            LruEntry {
                image,
                bytes: item_bytes,
                last_access: seq,
            },
        );
        self.bytes_used = self.bytes_used.saturating_add(item_bytes);
        true
    }
}

struct DecodeJob {
    key: String,
    row: CatalogRow,
    root: PathBuf,
    high_res: bool,
    generation: u64,
}

struct JobQueue {
    pending: VecDeque<DecodeJob>,
    in_flight: HashMap<String, u64>,
}

struct NegativeCache {
    limit: usize,
    entries: HashSet<String>,
    order: VecDeque<String>,
}

impl NegativeCache {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            entries: HashSet::new(),
            order: VecDeque::new(),
        }
    }

    fn contains(&self, key: &str) -> bool {
        self.entries.contains(key)
    }

    fn insert(&mut self, key: String) {
        if self.limit == 0 || self.entries.contains(&key) {
            return;
        }
        while self.entries.len() >= self.limit {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

struct SharedState {
    lru: Mutex<LruStore>,
    negative: Mutex<NegativeCache>,
    queue: Mutex<JobQueue>,
    condvar: Condvar,
    current_generation: AtomicU64,
    cancelled_count: AtomicU64,
    dirty: AtomicBool,
    shutdown: AtomicBool,
}

impl SharedState {
    fn is_stale(&self, job_generation: u64) -> bool {
        job_generation < self.current_generation.load(Ordering::Acquire)
    }

    fn finish_in_flight(&self, key: &str, generation: u64) {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        if queue.in_flight.get(key) == Some(&generation) {
            queue.in_flight.remove(key);
        }
    }

    fn record_cancelled(&self) {
        self.cancelled_count.fetch_add(1, Ordering::Relaxed);
    }

    fn run_job(&self, job: DecodeJob) {
        if self.is_stale(job.generation) {
            self.record_cancelled();
            self.finish_in_flight(&job.key, job.generation);
            return;
        }

        {
            let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            if queue
                .in_flight
                .get(&job.key)
                .is_some_and(|&latest| latest > job.generation)
            {
                self.record_cancelled();
                return;
            }
        }

        let preview = resolve_preview_bytes(&job.row, &job.root, job.high_res);
        let PreviewBytesResult::Bytes { data, mime, .. } = preview else {
            if self.is_stale(job.generation) {
                self.record_cancelled();
            } else {
                self.record_negative(job.key.clone());
            }
            self.finish_in_flight(&job.key, job.generation);
            return;
        };

        // Check viewport generation again right before the expensive RGBA decode.
        if self.is_stale(job.generation) {
            self.record_cancelled();
            self.finish_in_flight(&job.key, job.generation);
            return;
        }

        let Some(decoded) = decode_image_with_limits(&data) else {
            if self.is_stale(job.generation) {
                self.record_cancelled();
            } else {
                self.record_negative(job.key.clone());
            }
            self.finish_in_flight(&job.key, job.generation);
            return;
        };
        let rgba = decoded.to_rgba8();
        let width = rgba.width();
        let height = rgba.height();
        let cached = Arc::new(CachedImage::from_rgba(width, height, rgba.into_raw(), mime));

        if self.is_stale(job.generation) {
            self.record_cancelled();
            self.finish_in_flight(&job.key, job.generation);
            return;
        }

        let inserted = {
            let mut lru = self.lru.lock().unwrap_or_else(|e| e.into_inner());
            lru.insert(job.key.clone(), cached)
        };
        if inserted {
            self.dirty.store(true, Ordering::Release);
        } else {
            self.record_negative(job.key.clone());
        }
        self.finish_in_flight(&job.key, job.generation);
    }

    fn record_negative(&self, key: String) {
        let mut negative = self.negative.lock().unwrap_or_else(|e| e.into_inner());
        negative.insert(key);
    }

    fn pop_next_job(&self) -> Option<DecodeJob> {
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        // LIFO favors the most recently scrolled-to visible cards.
        queue.pending.pop_back()
    }
}

/// Bounded LRU texture cache backed by a fixed background decode thread pool.
pub struct TextureCache {
    shared: Arc<SharedState>,
    workers: Vec<JoinHandle<()>>,
}

impl TextureCache {
    /// Creates a grid thumbnail cache using [`DEFAULT_GRID_BUDGET_BYTES`] and [`DEFAULT_DECODE_WORKERS`].
    #[must_use]
    pub fn grid() -> Self {
        Self::with_budget_and_workers(DEFAULT_GRID_BUDGET_BYTES, DEFAULT_DECODE_WORKERS)
    }

    /// Creates a loupe texture cache using [`DEFAULT_LOUPE_BUDGET_BYTES`] and [`DEFAULT_DECODE_WORKERS`].
    #[must_use]
    pub fn loupe() -> Self {
        Self::with_budget_and_workers(DEFAULT_LOUPE_BUDGET_BYTES, DEFAULT_DECODE_WORKERS)
    }

    /// Creates a texture cache with an explicit byte budget and worker thread count.
    ///
    /// Passing `worker_count == 0` disables background threads so queued jobs can be stepped
    /// deterministically via [`Self::process_next_job`].
    #[must_use]
    pub fn with_budget_and_workers(budget_bytes: usize, worker_count: usize) -> Self {
        let shared = Arc::new(SharedState {
            lru: Mutex::new(LruStore::new(budget_bytes)),
            negative: Mutex::new(NegativeCache::new(DEFAULT_NEGATIVE_CACHE_LIMIT)),
            queue: Mutex::new(JobQueue {
                pending: VecDeque::new(),
                in_flight: HashMap::new(),
            }),
            condvar: Condvar::new(),
            current_generation: AtomicU64::new(0),
            cancelled_count: AtomicU64::new(0),
            dirty: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
        });

        let mut workers = Vec::with_capacity(worker_count);
        for index in 0..worker_count {
            let shared_worker = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("avicull-tex-{index}"))
                .spawn(move || worker_loop(shared_worker));
            if let Ok(join_handle) = handle {
                workers.push(join_handle);
            }
        }

        Self { shared, workers }
    }

    /// Returns the current monotonic viewport generation for this cache.
    #[must_use]
    pub fn current_generation(&self) -> u64 {
        self.shared.current_generation.load(Ordering::Acquire)
    }

    /// Advances or sets the active viewport generation without ever lowering it.
    ///
    /// The cache keeps a monotonic high-water mark so that late or stale callers can never
    /// make older in-flight generations current again. Stale queued/in-flight jobs are pruned
    /// immediately against the effective (maximum) generation.
    pub fn set_viewport_generation(&self, generation: u64) {
        let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        let effective = self
            .shared
            .current_generation
            .fetch_max(generation, Ordering::AcqRel)
            .max(generation);
        let before = queue.pending.len();
        queue.pending.retain(|job| job.generation >= effective);
        let pruned = before.saturating_sub(queue.pending.len()) as u64;
        if pruned > 0 {
            self.shared
                .cancelled_count
                .fetch_add(pruned, Ordering::Relaxed);
        }
        queue
            .in_flight
            .retain(|_, &mut existing_gen| existing_gen >= effective);
    }

    /// Enqueues a preview load/decode request for `key` tagged with viewport `generation`.
    pub fn request(
        &self,
        key: String,
        row: CatalogRow,
        root: PathBuf,
        high_res: bool,
        generation: u64,
    ) {
        if self.shared.is_stale(generation) {
            self.shared.record_cancelled();
            return;
        }

        {
            let mut lru = self.shared.lru.lock().unwrap_or_else(|e| e.into_inner());
            if lru.contains(&key) {
                let _ = lru.get(&key);
                return;
            }
        }
        {
            let negative = self
                .shared
                .negative
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if negative.contains(&key) {
                return;
            }
        }

        {
            let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            // Re-check under the queue lock so stale jobs cannot race past set_viewport_generation pruning.
            if self.shared.is_stale(generation) {
                self.shared.record_cancelled();
                return;
            }
            if queue
                .in_flight
                .get(&key)
                .is_some_and(|&existing| existing >= generation)
            {
                return;
            }
            queue.in_flight.insert(key.clone(), generation);
            queue.pending.push_back(DecodeJob {
                key,
                row,
                root,
                high_res,
                generation,
            });
        }
        self.shared.condvar.notify_one();
    }

    /// Looks up `key` in the cache, marking it most recently used on hit.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Arc<CachedImage>> {
        let mut lru = self.shared.lru.lock().unwrap_or_else(|e| e.into_inner());
        lru.get(key)
    }

    /// Inserts a pre-decoded RGBA image directly, evicting LRU entries to respect the byte budget.
    ///
    /// Returns `false` without modifying existing entries if `image.byte_size()` alone exceeds the budget.
    pub fn insert(&self, key: String, image: Arc<CachedImage>) -> bool {
        let mut lru = self.shared.lru.lock().unwrap_or_else(|e| e.into_inner());
        lru.insert(key, image)
    }

    /// Processes a single queued decode job synchronously, returning `true` if a job was popped.
    pub fn process_next_job(&self) -> bool {
        let Some(job) = self.shared.pop_next_job() else {
            return false;
        };
        self.shared.run_job(job);
        true
    }

    /// Atomically returns whether new images have finished decoding since the last call.
    #[must_use]
    pub fn take_dirty(&self) -> bool {
        self.shared.dirty.swap(false, Ordering::AcqRel)
    }

    /// Clears all entries from the bounded negative cache (e.g. after cloud hydration).
    pub fn clear_negative_cache(&self) {
        let mut negative = self
            .shared
            .negative
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        negative.clear();
    }

    /// Advances the viewport generation and clears pending jobs, LRU textures, and negative entries.
    pub fn reset(&self) {
        {
            let mut queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            self.shared
                .current_generation
                .fetch_add(1, Ordering::AcqRel);
            let pruned = queue.pending.len() as u64;
            queue.pending.clear();
            queue.in_flight.clear();
            if pruned > 0 {
                self.shared
                    .cancelled_count
                    .fetch_add(pruned, Ordering::Relaxed);
            }
        }
        {
            let mut lru = self.shared.lru.lock().unwrap_or_else(|e| e.into_inner());
            lru.entries.clear();
            lru.order.clear();
            lru.bytes_used = 0;
        }
        {
            let mut negative = self
                .shared
                .negative
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            negative.clear();
        }
        self.shared.dirty.store(false, Ordering::Release);
    }

    /// Returns `true` if `key` is currently suppressed in the bounded negative cache.
    #[must_use]
    pub fn is_negatively_cached(&self, key: &str) -> bool {
        let negative = self
            .shared
            .negative
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        negative.contains(key)
    }

    /// Returns a snapshot of cache occupancy, eviction count, and cancellation count.
    #[must_use]
    pub fn stats(&self) -> CacheStats {
        let lru = self.shared.lru.lock().unwrap_or_else(|e| e.into_inner());
        let negative = self
            .shared
            .negative
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        CacheStats {
            entry_count: lru.entries.len(),
            bytes_used: lru.bytes_used,
            evicted_count: lru.evicted_count,
            cancelled_count: self.shared.cancelled_count.load(Ordering::Relaxed),
            negative_count: negative.entries.len(),
        }
    }
}

fn decode_image_with_limits(data: &[u8]) -> Option<image::DynamicImage> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    let mut reader = image::ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    reader.limits(limits);
    reader.decode().ok()
}

impl Drop for TextureCache {
    fn drop(&mut self) {
        // Hold the queue lock while setting shutdown so workers cannot miss notify_all().
        {
            let _queue = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.shutdown.store(true, Ordering::Release);
        }
        self.shared.condvar.notify_all();
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

fn worker_loop(shared: Arc<SharedState>) {
    loop {
        let job = {
            let mut queue = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            while queue.pending.is_empty() && !shared.shutdown.load(Ordering::Acquire) {
                queue = shared
                    .condvar
                    .wait(queue)
                    .unwrap_or_else(|e| e.into_inner());
            }
            if shared.shutdown.load(Ordering::Acquire) {
                return;
            }
            queue.pending.pop_back()
        };

        if let Some(job) = job {
            shared.run_job(job);
        }
    }
}
