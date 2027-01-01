//! A graphics card, by OpenCL: found when the program runs, which starts without it and is built without its tools.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fmt::{Display, Formatter};
use std::io::Write;
use std::ops::Range;
use std::ptr::{null, null_mut};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};

type Pointer = *mut c_void;

/// The functions of OpenCL used here, by their names there.
macro_rules! functions {
    ($($name:ident($($type:ty),*) -> $result:ty;)*) => {
        #[allow(non_snake_case)]
        #[derive(Clone, Copy)]
        struct Functions { $($name: unsafe extern "system" fn($($type),*) -> $result,)* }

        impl Functions {
            fn load() -> Result<Self> {
                let library = Library::open().context("OpenCL is not installed: it comes with the driver of the card")?;
                Ok(Self { $($name: {
                    let found = library.find(CString::new(stringify!($name))?.as_c_str());
                    ensure!(!found.is_null(), "OpenCL lacks {}", stringify!($name));
                    // SAFETY: the function of this name has these arguments and this result, by the headers of OpenCL 1.2.
                    unsafe { std::mem::transmute::<Pointer, unsafe extern "system" fn($($type),*) -> $result>(found) }
                },)* })
            }
        }
    };
}

functions! {
    clGetPlatformIDs(u32, *mut Pointer, *mut u32) -> i32;
    clGetDeviceIDs(Pointer, u64, u32, *mut Pointer, *mut u32) -> i32;
    clGetDeviceInfo(Pointer, u32, usize, Pointer, *mut usize) -> i32;
    clCreateContext(*const isize, u32, *const Pointer, Pointer, Pointer, *mut i32) -> Pointer;
    clCreateCommandQueue(Pointer, Pointer, u64, *mut i32) -> Pointer;
    clCreateProgramWithSource(Pointer, u32, *const *const c_char, *const usize, *mut i32) -> Pointer;
    clBuildProgram(Pointer, u32, *const Pointer, *const c_char, Pointer, Pointer) -> i32;
    clGetProgramBuildInfo(Pointer, Pointer, u32, usize, Pointer, *mut usize) -> i32;
    clCreateKernel(Pointer, *const c_char, *mut i32) -> Pointer;
    clCreateBuffer(Pointer, u64, usize, Pointer, *mut i32) -> Pointer;
    clReleaseMemObject(Pointer) -> i32;
    clSetKernelArg(Pointer, u32, usize, *const c_void) -> i32;
    clEnqueueWriteBuffer(Pointer, Pointer, u32, usize, usize, *const c_void, u32, *const Pointer, *mut Pointer) -> i32;
    clEnqueueReadBuffer(Pointer, Pointer, u32, usize, usize, Pointer, u32, *const Pointer, *mut Pointer) -> i32;
    clEnqueueFillBuffer(Pointer, Pointer, *const c_void, usize, usize, usize, u32, *const Pointer, *mut Pointer) -> i32;
    clEnqueueNDRangeKernel(Pointer, Pointer, u32, *const usize, *const usize, *const usize, u32, *const Pointer, *mut Pointer) -> i32;
    clFlush(Pointer) -> i32;
    clWaitForEvents(u32, *const Pointer) -> i32;
    clGetEventInfo(Pointer, u32, usize, Pointer, *mut usize) -> i32;
    clGetEventProfilingInfo(Pointer, u32, usize, Pointer, *mut usize) -> i32;
    clReleaseEvent(Pointer) -> i32;
}

/// The library of OpenCL, never closed.
struct Library(Pointer);

#[cfg(not(windows))]
impl Library {
    fn open() -> Option<Self> {
        const NOW: i32 = 2;
        // SAFETY: the name ends with a zero; loading a driver runs its own code, which is trusted.
        let library = unsafe { dlopen(c"libOpenCL.so.1".as_ptr(), NOW) };
        (!library.is_null()).then_some(Self(library))
    }

    fn find(&self, name: &CStr) -> Pointer {
        // SAFETY: the library is open, and the name ends with a zero.
        unsafe { dlsym(self.0, name.as_ptr()) }
    }
}

#[cfg(not(windows))]
unsafe extern "C" {
    fn dlopen(name: *const c_char, flags: i32) -> Pointer;
    fn dlsym(library: Pointer, name: *const c_char) -> Pointer;
    fn _exit(code: i32) -> !;
}

#[cfg(windows)]
impl Library {
    fn open() -> Option<Self> {
        use windows_sys::Win32::System::LibraryLoader::{
            LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExA,
        };
        let name = c"OpenCL.dll".as_ptr().cast();
        // SAFETY: the name ends with a zero; loading a driver runs its own code, which is trusted.
        let library = unsafe { LoadLibraryExA(name, null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        (!library.is_null()).then_some(Self(library))
    }

    fn find(&self, name: &CStr) -> Pointer {
        use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
        // SAFETY: the library is open, and the name ends with a zero.
        let found = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) };
        found.map_or(null_mut(), |found| found as Pointer)
    }
}

// The numbers of the headers of OpenCL.
const GPU: u64 = 4;
const NAME: u32 = 0x102B;
const EXTENSIONS: u32 = 0x1030;
const MEMORY: u32 = 0x101F;
const LARGEST_BUFFER: u32 = 0x1010;
const ADDRESS: u32 = 0x410F;
const SINGLE_PRECISION: u32 = 0x101B;
/// Subnormal numbers, rounding to the nearest, division and square root rounded so too.
const ROUNDS_AS_THE_PROCESSOR: u64 = 1 | 1 << 2 | 1 << 7;
const BUILD_LOG: u32 = 0x1183;
const READ_WRITE: u64 = 1;
const PROFILING: u64 = 2;
const STATUS: u32 = 0x11D3;
const BEGINNING: u32 = 0x1282;
const END: u32 = 0x1283;

fn check(code: i32) -> Result<()> {
    ensure!(
        code == 0,
        "the graphics card failed (OpenCL error {code}{})",
        match code {
            -4 | -5 | -6 | -61 => ", not enough memory",
            _ => "",
        }
    );
    Ok(())
}

/// Where a card is plugged: the domain, the bus, the device and the function of PCI. Written as `lspci` does: 01:00.0, after
/// the domain if it is not 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Address([u32; 4]);

impl FromStr for Address {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let read = || {
            let number = |text: &str| {
                let is_plain = text.bytes().all(|byte| byte.is_ascii_hexdigit());
                u32::from_str_radix(text, 16).ok().filter(|_| is_plain)
            };
            let (place, function) = text.rsplit_once('.')?;
            let (place, device) = place.rsplit_once(':')?;
            let (domain, bus) = place.rsplit_once(':').unwrap_or(("0", place));
            let numbers = [number(domain)?, number(bus)?, number(device)?];
            Some(Self([
                numbers[0],
                numbers[1],
                numbers[2],
                number(function)?,
            ]))
        };
        read().ok_or("expected an address such as 01:00.0")
    }
}

impl Display for Address {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        let [domain, bus, device, function] = self.0;
        if domain > 0 {
            write!(f, "{domain:04x}:")?;
        }
        write!(f, "{bus:02x}:{device:02x}.{function:x}")
    }
}

/// How long the card may leave a wait without an answer, in seconds. Chosen by us, over a thousand times the longest measured:
/// 0.05 s, with a GeForce RTX 2080 Ti, at Munich, on one day of July 2026, cells of 20, 100 and 1000 m.
const SILENCE_S: u32 = 60;

/// Stops the program when the card no longer answers, as after a suspend of the computer: the driver would wait for ever, and
/// its wait cannot be interrupted. All that is asked of the card once it is open is watched, but for the compilation, which a
/// driver may take long to do.
struct Watch(Arc<AtomicU32>);

impl Watch {
    /// Counts the ticks by a thread of its own, rather than read a clock, which may count the time of a suspend.
    fn new(tick: Duration, stop: impl FnOnce() + Send + 'static) -> Self {
        let ticks = Arc::new(AtomicU32::new(0));
        let watched = ticks.clone();
        std::thread::spawn(move || {
            while Self::count(&watched) <= SILENCE_S {
                std::thread::sleep(tick);
            }
            stop();
        });
        Self(ticks)
    }

    /// One tick more for the wait under way: 0 without one.
    fn count(ticks: &AtomicU32) -> u32 {
        let more = |ticks: u32| (ticks > 0).then_some(ticks + 1);
        ticks.fetch_update(Relaxed, Relaxed, more).unwrap_or(0)
    }

    /// Waits for the card, which only one thread does at a time.
    fn during<T>(&self, wait: impl FnOnce() -> T) -> T {
        self.0.store(1, Relaxed);
        let answer = wait();
        self.0.store(0, Relaxed);
        answer
    }
}

/// Ends the program at once: the usual way lets the driver tidy up, which may wait for the card too.
fn leave() -> ! {
    #[cfg(not(windows))]
    // SAFETY: it only ends the program.
    unsafe {
        _exit(1)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: it only ends this program.
        unsafe { TerminateProcess(GetCurrentProcess(), 1) };
        std::process::abort()
    }
}

/// A card that rounds as the processor does. What is asked of it is done in order, but for the writes, which do not wait for
/// the computations.
pub struct Card {
    functions: Functions,
    device: Pointer,
    context: Pointer,
    queue: Pointer,
    writes: Pointer,
    watch: Watch,
    pub name: String,
    /// Whether the user asked for this one: then nothing else computes in its place.
    pub is_wanted: bool,
    /// How long it takes for a work always the same, which tells its speed whatever its brand.
    pub trial: Duration,
}

/// The memory a computation needs, in bytes: in all, and for its largest buffer.
pub struct Need {
    pub all: u64,
    pub largest: u64,
}

// SAFETY: OpenCL allows its functions from several threads, but for the arguments of a kernel, which only `Kernel::run` sets,
// by an exclusive reference.
unsafe impl Send for Card {}
unsafe impl Sync for Card {}

/// Some memory of a card.
pub struct Buffer<'a> {
    card: &'a Card,
    memory: Pointer,
    size: usize,
}

/// A program of the card.
pub struct Kernel<'a> {
    card: &'a Card,
    kernel: Pointer,
    /// What it was asked for and is not known to be done.
    asked: Vec<Pointer>,
}

// SAFETY: as for the card.
unsafe impl Send for Buffer<'_> {}
unsafe impl Send for Kernel<'_> {}

/// What a buffer may hold: numbers side by side, right whatever their bits.
///
/// # Safety
/// The type has no gap, and any bits are a value of it.
pub unsafe trait Plain: Copy {}
// SAFETY: plain numbers.
unsafe impl Plain for u32 {}
unsafe impl Plain for u64 {}
unsafe impl Plain for f32 {}

impl Functions {
    fn text(&self, device: Pointer, what: u32) -> Result<String> {
        let mut size = 0;
        // SAFETY: with no place to write to, only the size is told.
        check(unsafe { (self.clGetDeviceInfo)(device, what, 0, null_mut(), &raw mut size) })?;
        let mut text = vec![0_u8; size];
        let to = text.as_mut_ptr().cast();
        // SAFETY: the size is that of the text.
        check(unsafe { (self.clGetDeviceInfo)(device, what, size, to, null_mut()) })?;
        let text = String::from_utf8_lossy(&text);
        Ok(text.trim_end_matches('\0').trim().to_owned())
    }

    fn number(&self, device: Pointer, what: u32) -> Result<u64> {
        let mut number = 0_u64;
        let to = (&raw mut number).cast();
        // SAFETY: the numbers asked for are of 64 bits.
        check(unsafe { (self.clGetDeviceInfo)(device, what, 8, to, null_mut()) })?;
        Ok(number)
    }

    /// Where a card is plugged, if its driver tells it.
    fn address(&self, device: Pointer) -> Result<Option<Address>> {
        if !self.has(device, "cl_khr_pci_bus_info")? {
            return Ok(None);
        }
        let mut numbers = [0_u32; 4];
        let (to, size) = (numbers.as_mut_ptr().cast(), size_of_val(&numbers));
        // SAFETY: the extension gives four numbers of 32 bits.
        check(unsafe { (self.clGetDeviceInfo)(device, ADDRESS, size, to, null_mut()) })?;
        Ok(Some(Address(numbers)))
    }

    /// The graphics cards of every driver.
    fn devices(&self) -> Vec<Pointer> {
        const MOST: u32 = 16;
        let mut platforms = [null_mut(); MOST as usize];
        let mut count = 0;
        // Without a driver, this fails.
        // SAFETY: there is room for as many as told.
        let code = unsafe { (self.clGetPlatformIDs)(MOST, platforms.as_mut_ptr(), &raw mut count) };
        let count = if code == 0 { count.min(MOST) } else { 0 };
        let mut all = Vec::new();
        for platform in &platforms[..count as usize] {
            let mut devices = [null_mut(); MOST as usize];
            let mut count = 0;
            // It fails where there is none.
            // SAFETY: there is room for as many as told.
            let code = unsafe {
                (self.clGetDeviceIDs)(*platform, GPU, MOST, devices.as_mut_ptr(), &raw mut count)
            };
            if code == 0 {
                all.extend(&devices[..count.min(MOST) as usize]);
            }
        }
        all
    }

    /// An error if a card cannot give the same bits as the processor, or lacks memory.
    fn check_suits(&self, device: Pointer, need: &Need) -> Result<()> {
        let rounding = self.number(device, SINGLE_PRECISION)?;
        ensure!(
            rounding & ROUNDS_AS_THE_PROCESSOR == ROUNDS_AS_THE_PROCESSOR,
            "does not round as the processor does"
        );
        ensure!(
            self.has(device, "cl_khr_fp64")?,
            "has no numbers of 64 bits"
        );
        ensure!(
            self.has(device, "cl_khr_int64_base_atomics")?,
            "has no sums of 64 bits"
        );
        ensure!(
            need.all <= self.number(device, MEMORY)?
                && need.largest <= self.number(device, LARGEST_BUFFER)?,
            "may lack the memory for the map"
        );
        Ok(())
    }

    fn has(&self, device: Pointer, extension: &str) -> Result<bool> {
        let all = self.text(device, EXTENSIONS)?;
        Ok(all.split(' ').any(|name| name == extension))
    }
}

impl Card {
    /// The card at an address, or without one, the fastest at its trial among those that can compute the same as the processor
    /// and have the memory needed.
    pub fn open(wanted: Option<Address>, need: &Need) -> Result<Self> {
        let functions = Functions::load()?;
        let (mut usable, mut refused, mut found) = (Vec::new(), Vec::new(), Vec::new());
        for device in functions.devices() {
            let name = functions.text(device, NAME).unwrap_or_default();
            // A card that does not answer leaves the others usable.
            let address = functions.address(device).unwrap_or_default();
            if wanted.is_some() && address != wanted {
                let told = address.map_or("not known".to_owned(), |address| address.to_string());
                found.push(format!("{name} (address {told})"));
                continue;
            }
            let card = functions
                .check_suits(device, need)
                .and_then(|()| Self::of(functions, device, name.clone(), wanted.is_some()));
            match card {
                Ok(card) => usable.push(card),
                Err(error) => refused.push(format!("{name} {error:#}")),
            }
        }
        if let Some(fastest) = usable.into_iter().min_by_key(|card| card.trial) {
            return Ok(fastest);
        }
        if !refused.is_empty() {
            bail!("no graphics card can be used: {}", refused.join("; "));
        }
        match wanted {
            Some(wanted) if !found.is_empty() => bail!(
                "no graphics card at the address {wanted}; found by OpenCL: {}",
                found.join("; ")
            ),
            _ => bail!("no graphics card found by OpenCL"),
        }
    }

    fn of(functions: Functions, device: Pointer, name: String, is_wanted: bool) -> Result<Self> {
        let mut code = 0;
        // SAFETY: one device is given, and nothing optional.
        let context = unsafe {
            (functions.clCreateContext)(
                null(),
                1,
                &raw const device,
                null_mut(),
                null_mut(),
                &raw mut code,
            )
        };
        check(code)?;
        let mut queue = || {
            // SAFETY: the device is that of the context.
            let queue = unsafe {
                (functions.clCreateCommandQueue)(context, device, PROFILING, &raw mut code)
            };
            check(code).map(|()| queue)
        };
        let (queue, writes) = (queue()?, queue()?);
        let mut card = Self {
            functions,
            device,
            context,
            queue,
            writes,
            watch: Watch::new(Duration::from_secs(1), {
                let name = name.clone();
                move || {
                    // Where it cannot be written, the program stops all the same.
                    _ = writeln!(
                        std::io::stderr(),
                        "error: {name} has not answered for {SILENCE_S} s, perhaps since a suspend of the computer: run the program again, or add --cpu to do without the card"
                    );
                    leave()
                }
            }),
            name,
            is_wanted,
            trial: Duration::ZERO,
        };
        card.trial = card.try_out()?;
        Ok(card)
    }

    /// Times a work always the same, chosen by us.
    fn try_out(&self) -> Result<Duration> {
        const GROUPS: usize = 4096;
        const SIDE: usize = 8;
        // Multiplications and additions mostly, some divisions and roots, as in the computation of the sound.
        const PROGRAM: &str = "__kernel void trial(__global float *out) {
            float x = (float)get_global_id(0), y = (float)get_global_id(1), sum = 0.0f;
            for (int i = 0; i < 500; i++) {
                x = x * 0.999f + 0.5f;
                y = y * 0.998f + x * 0.001f;
                float far = sqrt(x * x + y * y + 1.0f);
                sum = sum * 0.9f + (x * 0.3f + y * 0.7f) / far;
            }
            out[get_global_id(1) * get_global_size(0) + get_global_id(0)] = sum;
        }";
        let mut kernel = self.kernel(PROGRAM, c"trial", "-cl-std=CL1.2")?;
        let out = self.buffer::<f32>(GROUPS * SIDE * SIDE)?;
        let mut shortest = Duration::MAX;
        // A card at rest is slow at first.
        for _ in 0..10 {
            kernel.run(&[&out], 0..GROUPS, SIDE)?;
            shortest = shortest.min(kernel.finish()?);
        }
        ensure!(!shortest.is_zero(), "does not tell how long it works");
        Ok(shortest)
    }

    /// Compiles a program, by the driver.
    pub fn kernel(&self, source: &str, name: &CStr, options: &str) -> Result<Kernel<'_>> {
        let functions = &self.functions;
        let (text, length, mut code) = (source.as_ptr().cast(), source.len(), 0);
        // SAFETY: one text is given, with its length.
        let program = unsafe {
            (functions.clCreateProgramWithSource)(
                self.context,
                1,
                &raw const text,
                &raw const length,
                &raw mut code,
            )
        };
        check(code)?;
        let options = CString::new(options)?;
        // SAFETY: the device is that of the context; without a function to call, it waits for the end.
        let code = unsafe {
            (functions.clBuildProgram)(
                program,
                1,
                &raw const self.device,
                options.as_ptr(),
                null_mut(),
                null_mut(),
            )
        };
        if code != 0 {
            let mut log = vec![0_u8; 1 << 16];
            let to = log.as_mut_ptr().cast();
            // SAFETY: the size is that of the log; where it is too short, nothing is written.
            unsafe {
                (functions.clGetProgramBuildInfo)(
                    program,
                    self.device,
                    BUILD_LOG,
                    log.len(),
                    to,
                    null_mut(),
                );
            }
            let log = String::from_utf8_lossy(&log);
            bail!(
                "{} cannot compile its program (OpenCL error {code}): {}",
                self.name,
                log.trim_end_matches('\0').trim()
            );
        }
        let mut code = 0;
        // SAFETY: the program is built, and the name ends with a zero.
        let kernel = unsafe { (functions.clCreateKernel)(program, name.as_ptr(), &raw mut code) };
        check(code)?;
        Ok(Kernel {
            card: self,
            kernel,
            asked: Vec::new(),
        })
    }

    /// Waits for what an event is of, checks that it was done, and gives how long the card worked on it.
    fn finish(&self, event: Pointer) -> Result<Duration> {
        let functions = &self.functions;
        let (mut status, mut times) = (0_i32, [0_u64; 2]);
        // SAFETY: each event is given here once, by the one who asked for it; a status has 32 bits and a time 64.
        unsafe {
            let waited = self
                .watch
                .during(|| (functions.clWaitForEvents)(1, &raw const event));
            let to = (&raw mut status).cast();
            let known = (functions.clGetEventInfo)(event, STATUS, 4, to, null_mut());
            for (time, what) in times.iter_mut().zip([BEGINNING, END]) {
                let to = (&raw mut *time).cast();
                // Without a time, the card is told idle: nothing else depends on it.
                (functions.clGetEventProfilingInfo)(event, what, 8, to, null_mut());
            }
            (functions.clReleaseEvent)(event);
            // Below 0, the work failed: its own error comes first.
            check(status.min(0))?;
            check(waited)?;
            check(known)?;
        }
        Ok(Duration::from_nanos(times[1].saturating_sub(times[0])))
    }

    /// Room for so many numbers.
    pub fn buffer<T: Plain>(&self, count: usize) -> Result<Buffer<'_>> {
        // An empty one is refused.
        let size = size_of::<T>() * count.max(1);
        let mut code = 0;
        // SAFETY: no memory of the processor is given.
        let memory = self.watch.during(|| unsafe {
            (self.functions.clCreateBuffer)(
                self.context,
                READ_WRITE,
                size,
                null_mut(),
                &raw mut code,
            )
        });
        check(code)?;
        Ok(Buffer {
            card: self,
            memory,
            size,
        })
    }
}

impl Buffer<'_> {
    /// Writes zeros, and waits for it.
    pub fn clear(&self) -> Result<()> {
        let (zero, mut event) = (0_u32, null_mut());
        // SAFETY: the size is that of the buffer, made of numbers of 4 or 8 bytes; the pattern is copied at once.
        check(self.card.watch.during(|| unsafe {
            (self.card.functions.clEnqueueFillBuffer)(
                self.card.queue,
                self.memory,
                (&raw const zero).cast(),
                size_of_val(&zero),
                0,
                self.size,
                0,
                null(),
                &raw mut event,
            )
        }))?;
        self.card.finish(event)?;
        Ok(())
    }

    /// Writes numbers from a place, given in numbers, and waits for it, but not for the computations: none under way may use
    /// this buffer.
    pub fn write<T: Plain>(&self, at: usize, numbers: &[T]) -> Result<()> {
        let (at, size) = (at * size_of::<T>(), size_of_val(numbers));
        assert!(at + size <= self.size);
        if size == 0 {
            return Ok(());
        }
        // SAFETY: it is within the buffer, and waited for.
        check(self.card.watch.during(|| unsafe {
            (self.card.functions.clEnqueueWriteBuffer)(
                self.card.writes,
                self.memory,
                1,
                at,
                size,
                numbers.as_ptr().cast(),
                0,
                null(),
                null_mut(),
            )
        }))
    }

    /// Reads numbers from a place, given in numbers, once what was asked of the card before is done.
    pub fn read<T: Plain>(&self, at: usize, numbers: &mut [T]) -> Result<()> {
        let (at, size) = (at * size_of::<T>(), size_of_val(numbers));
        assert!(at + size <= self.size);
        // SAFETY: it is within the buffer, and waited for; any bits are a number.
        check(self.card.watch.during(|| unsafe {
            (self.card.functions.clEnqueueReadBuffer)(
                self.card.queue,
                self.memory,
                1,
                at,
                size,
                numbers.as_mut_ptr().cast(),
                0,
                null(),
                null_mut(),
            )
        }))
    }

    pub fn holds<T: Plain>(&self, count: usize) -> bool {
        size_of::<T>() * count <= self.size
    }
}

impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        // SAFETY: nothing uses it any more; the card keeps it until what was asked is done.
        self.card
            .watch
            .during(|| unsafe { (self.card.functions.clReleaseMemObject)(self.memory) });
    }
}

impl Kernel<'_> {
    /// Asks for some groups of `side` by `side` computations, without waiting. The arguments are those of the program, all of
    /// them buffers.
    pub fn run(&mut self, buffers: &[&Buffer], groups: Range<usize>, side: usize) -> Result<()> {
        let functions = &self.card.functions;
        for (i, buffer) in (0..).zip(buffers) {
            let memory = (&raw const buffer.memory).cast();
            // SAFETY: a buffer is given by its address, which is copied at once.
            check(unsafe {
                (functions.clSetKernelArg)(self.kernel, i, size_of::<Pointer>(), memory)
            })?;
        }
        let (first, all) = ([groups.start * side, 0], [groups.len() * side, side]);
        let mut event = null_mut();
        // SAFETY: the sizes are of two dimensions; the card refuses a program that lacks an argument.
        check(self.card.watch.during(|| unsafe {
            (functions.clEnqueueNDRangeKernel)(
                self.card.queue,
                self.kernel,
                2,
                first.as_ptr(),
                all.as_ptr(),
                [side, side].as_ptr(),
                0,
                null(),
                &raw mut event,
            )
        }))?;
        self.asked.push(event);
        // SAFETY: the queue is that of the card.
        check(
            self.card
                .watch
                .during(|| unsafe { (functions.clFlush)(self.card.queue) }),
        )
    }

    /// Waits for what was asked, checks that it was done, and gives how long the card worked on it.
    pub fn finish(&mut self) -> Result<Duration> {
        let events = self.asked.drain(..);
        events.map(|event| self.card.finish(event)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_card_that_does_not_answer_stops_the_program() {
        let (stop, stopped) = channel();
        let watch = Watch::new(Duration::from_millis(1), move || stop.send(()).unwrap());
        // The wait ends only because the program is told to stop.
        let told = watch.during(|| stopped.recv_timeout(Duration::from_secs(60)));
        assert_eq!(told, Ok(()));
    }

    #[test]
    fn each_wait_is_counted_from_its_beginning() {
        let watch = Watch(Arc::new(AtomicU32::new(0)));
        let count = || Watch::count(&watch.0);
        assert_eq!([count(), count()], [0, 0]);
        assert_eq!(watch.during(|| [count(), count()]), [1, 2]);
        assert_eq!(count(), 0);
        assert_eq!(watch.during(count), 1);
    }

    #[test]
    fn an_address_is_read_as_lspci_writes_it() {
        for (text, numbers) in [
            ("01:00.0", [0, 1, 0, 0]),
            ("0a:1f.3", [0, 10, 31, 3]),
            ("0002:01:00.0", [2, 1, 0, 0]),
        ] {
            let address: Address = text.parse().unwrap();
            assert_eq!(address, Address(numbers));
            assert_eq!(address.to_string(), text);
        }
        // As `nvidia-smi` writes it.
        assert_eq!("00000000:01:00.0".parse(), Ok(Address([0, 1, 0, 0])));
        for wrong in [
            "", "1", "01:00", "2080", "01:00.", ":00.0", "01:+0.0", "01:0g.0",
        ] {
            assert!(wrong.parse::<Address>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn an_error_of_the_card_stops_the_computation() {
        assert!(check(0).is_ok());
        let told = |code: i32| check(code).unwrap_err().to_string();
        assert!(told(-4).contains("error -4, not enough memory"));
        assert!(told(-54).contains("error -54)"));
    }

    #[test]
    fn a_card_must_round_in_the_three_ways_of_the_processor() {
        // CL_FP_DENORM, CL_FP_ROUND_TO_NEAREST and CL_FP_CORRECTLY_ROUNDED_DIVIDE_SQRT, of `cl.h`.
        assert_eq!(ROUNDS_AS_THE_PROCESSOR, 0x01 + 0x04 + 0x80);
    }

    #[test]
    fn a_card_is_found_at_its_address_and_nowhere_else() {
        let need = Need { all: 1, largest: 1 };
        let card = match Card::open(None, &need) {
            Ok(card) => card,
            // As in the test of the bits it gives.
            Err(error) if std::env::var_os("OVERFLIGHT_TEST_CARD").is_some() => panic!("{error:#}"),
            Err(error) => return eprintln!("NOT TESTED: {error:#}"),
        };
        let has = |extension: &str| card.functions.has(card.device, extension).unwrap();
        assert!(has("cl_khr_fp64") && !has("cl_khr_none"));
        let address = card.functions.address(card.device).unwrap();
        assert_eq!(address.is_some(), has("cl_khr_pci_bus_info"));
        if address.is_some() {
            let same = Card::open(address, &need).unwrap();
            assert_eq!(same.functions.address(same.device).unwrap(), address);
            assert!(same.is_wanted && !card.is_wanted);
        }
        let buffer = card.buffer::<f32>(4).unwrap();
        assert!(buffer.holds::<f32>(4) && !buffer.holds::<f32>(5));
        buffer.write(0, &[1.0f32, 2.0, 3.0, 4.0]).unwrap();
        let mut end = [0.0f32; 2];
        buffer.read(2, &mut end).unwrap();
        assert_eq!(end, [3.0, 4.0]);
        let nowhere = Address([0xffff, 0xff, 0x1f, 7]);
        let refused = Card::open(Some(nowhere), &need).err().unwrap().to_string();
        assert!(refused.contains("found by OpenCL: "), "{refused}");
        if let Some(address) = address {
            assert!(refused.contains(&address.to_string()), "{refused}");
        }
    }
}
