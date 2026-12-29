---
layout: post
title:  "Embedded Rust from Scratch: Serials and DMA"
footnotes: fold
image: /assets/embedded-rust-from-scratch/pic32cm-pl-curiosity-nano.webp
---

## Segger's RTT

[SEGGER's Real Time Transfer (RTT)][rtt_docs] is a technology for transfering data between a embedded device and a host machine, using the on-chip debugger as the transport mechanism. It can be used, for example, to print debug logs.

In it, the device keeps a ring buffer in RAM, then a RTT viewer (like [JLinkRTTViewer], or, in our case, [probe-rs]) uses the debugger to periodically read the data written to the ring buffer (TODO: polling or breakpoints?).

The alternative would be to use a serial peripheral and a few pins to transmit the log data. However, this requires dedicated hardware resources, which may represent a non-negligible cost for some projects.

The advantage of RTT is that it uses the debug interface, which is likely already available for flashing, at no extra cost. The disadvantage is that it requires attaching to the debug interface, which may not work well with certain chip security features or power-saving mechanisms.

The official way of using RTT in ones firmware is by download the official C library sources from [this Github repository][rtt_github], and including it in your project.

For a Rust project, it is possible to link C code into it, but the easiest way is to just add the [`rtt-target` crate] as a dependency. I initially intended to do that, but it depends on providing a critical section implementation compatible with the `critical-section` crate, which is a abstraction made by the [Embedded device Working Group][rust-embedded-wg] for sharing a platform-specific critical-section implementation across many HAL crates, in a platform-agnostic way.


[_segger_rtt]: https://www.segger.com/products/debug-probes/j-link/technology/about-real-time-transfer/
[rtt_docs]: https://kb.segger.com/RTT
[JLinkRTTViewer]: https://www.segger.com/products/debug-probes/j-link/tools/rtt-viewer/
[rtt_github]: https://github.com/SEGGERMicro/RTT
[`rtt` crate]: https://crates.io/crates/rtt-target
[critical-section]: 
[rust-embedded-wg]: https://github.com/rust-embedded/wg


Unfortunatelly, the way I implemented critical-section in my crate is incompatible with that abstraction[^critical-section-diffs]. So I took this as a oportunity to also implement the RTT support from scratch.

[^critical-section-diffs]: In my implementation, reentrancy is not allowed but in the `critical-section` crate it is.

Implementing it is quite simple, you just need to add a struct in RAM, called the RTT Control Block, somewhere in memory. The Control Block starts with a magic ID, so the RTT viewer can scan the RAM to find where the Control Block is. Optionally, you can also add the address of the control block in the offset 0x20 of the vector table. The viewer could check the `_SEGGER_RTT` symbol address, if it have access to the firwmare ELF file.

As far as I know, the layout of the Control Block is not specified in any documentation by SEGGER, so its layout is only officially defined by the official RTT library. So in `SEGGER_RTT.h`:

```c source=https://github.com/wez/jlink_rtt/blob/e08596104f70bcfd0e292cf233cf1933874a5653/rtt/src/lib.rs
// Description for a circular buffer (also called "ring buffer")
// which is used as up-buffer (T->H)
typedef struct {
  const     char*    sName;         // Optional name. Standard names so far are: "Terminal", "SysView", "J-Scope_t4i4"
            char*    pBuffer;       // Pointer to start of buffer
            unsigned SizeOfBuffer;  // Buffer size in bytes. Note that one byte is lost, as this implementation does not fill up the buffer in order to avoid the problem of being unable to distinguish between full and empty.
            unsigned WrOff;         // Position of next item to be written by either target.
  volatile  unsigned RdOff;         // Position of next item to be read by host. Must be volatile since it may be modified by host.
            unsigned Flags;         // Contains configuration flags. Flags[31:24] are used for validity check and must be zero. Flags[23:2] are reserved for future use. Flags[1:0] = RTT operating mode.
} SEGGER_RTT_BUFFER_UP;

//
// Description for a circular buffer (also called "ring buffer")
// which is used as down-buffer (H->T)
//
typedef struct {
  const     char*    sName;         // Optional name. Standard names so far are: "Terminal", "SysView", "J-Scope_t4i4"
            char*    pBuffer;       // Pointer to start of buffer
            unsigned SizeOfBuffer;  // Buffer size in bytes. Note that one byte is lost, as this implementation does not fill up the buffer in order to avoid the problem of being unable to distinguish between full and empty.
  volatile  unsigned WrOff;         // Position of next item to be written by host. Must be volatile since it may be modified by host.
            unsigned RdOff;         // Position of next item to be read by target (down-buffer).
            unsigned Flags;         // Contains configuration flags. Flags[31:24] are used for validity check and must be zero. Flags[23:2] are reserved for future use. Flags[1:0] = RTT operating mode.
} SEGGER_RTT_BUFFER_DOWN;

//
// RTT control block which describes the number of buffers available
// as well as the configuration for each buffer
//
//
typedef struct {
  char                    acID[16];                                 // Initialized to "SEGGER RTT"
  int                     MaxNumUpBuffers;                          // Initialized to SEGGER_RTT_MAX_NUM_UP_BUFFERS (type. 2)
  int                     MaxNumDownBuffers;                        // Initialized to SEGGER_RTT_MAX_NUM_DOWN_BUFFERS (type. 2)
  SEGGER_RTT_BUFFER_UP    aUp[SEGGER_RTT_MAX_NUM_UP_BUFFERS];       // Up buffers, transferring information up from target via debug probe to host
  SEGGER_RTT_BUFFER_DOWN  aDown[SEGGER_RTT_MAX_NUM_DOWN_BUFFERS];   // Down buffers, transferring information down from host via debug probe to target
#if SEGGER_RTT__CB_PADDING
  unsigned char           aDummy[SEGGER_RTT__CB_PADDING];
#endif
} SEGGER_RTT_CB;
```

The equivalent Rust would be:

```rust
/// Description for a circular buffer (also called "ring buffer")
/// which is used as up-buffer (T->H)
struct BufferUp {
    /// Optional name. Standard names so far are: "Terminal", "SysView", "J-Scope_t4i4"
    name: *const u8,
    /// Pointer to start of buffer
    buffer: *mut u8,
    /// Buffer size in bytes. Note that one byte is lost, as this implementation does not fill up the buffer in order to avoid the problem of being unable to distinguish between full and empty.
    buffer_size: u32,
    /// Position of next item to be written by either target.
    write_offset: u32,
    /// Position of next item to be read by host. Must be volatile since it may be modified by host.
    read_offset: u32,
    /// Contains configuration flags. Flags[31:24] are used for validity check and must be zero. Flags[23:2] are reserved for future use. Flags[1:0] = RTT operating mode.
    flags: u32,
}

/// Description for a circular buffer (also called "ring buffer")
/// which is used as down-buffer (H->T)
struct BufferDown {
    // Optional name. Standard names so far are: "Terminal", "SysView", "J-Scope_t4i4"
    name: *const u8,
    // Pointer to start of buffer
    buffer: *mut u8,
    // Buffer size in bytes. Note that one byte is lost, as this implementation does not fill up the buffer in order to avoid the problem of being unable to distinguish between full and empty.
    buffer_size: u32,
    // Position of next item to be written by host. Must be volatile since it may be modified by host.
    write_offset: u32,
    // Position of next item to be read by target (down-buffer).
    read_offset: u32,
    // Contains configuration flags. Flags[31:24] are used for validity check and must be zero. Flags[23:2] are reserved for future use. Flags[1:0] = RTT operating mode.
    flags: u32,
}

/// RTT control block which describes the number of buffers available
/// as well as the configuration for each buffer
struct RttControlBlock<const U: usize, const D: usize> {
    // Initialized to "SEGGER RTT"
    id: [u8; 16],
    // Initialized to SEGGER_RTT_MAX_NUM_UP_BUFFERS (type. 2)
    max_number_up_buffers: i32,
    // Initialized to SEGGER_RTT_MAX_NUM_DOWN_BUFFERS (type. 2)
    max_number_down_buffers: i32,
    // Up buffers, transferring information up from target via debug probe to host
    up_buffers: [BufferUp; U],
    // Down buffers, transferring information down from host via debug probe to target
    down_buffers: [BufferUp; D],
}

pub enum RttMode {
    /// Skip. Do not block, output nothing. (Default)
    NoBlockSkip,
    /// Trim: Do not block, output as much as fits.
    NoBlockTrim,
    /// Block: Wait until there is space in the buffer.
    BlockIfFifoFull,
}
``` 

Then we define a method for initializing the Control Block. I defined a `const` method to allow initializing the `RttControlBlock` at compile time. Or, to be more precise, as soon as `.data` is copied into RAM by the runtime initialization.

```rust
pub struct Buffer {
    pub name: &'static CStr,
    pub buffer: &'static mut [u8],
    pub mode: RttMode,
}

impl<const U: usize, const D: usize> RttControlBlock<U, D> {
    pub const fn initialized(
        mut up_buffers: [Buffer; U],
        mut down_buffers: [Buffer; D],
    ) -> Self {
        Self {
            // id: [0; 16],
            id: *b"SEGGER RTT\0\0\0\0\0\0",
            max_number_up_buffers: U as i32,
            max_number_down_buffers: D as i32,
            up_buffers: {
                let mut buffers = [BufferUp {
                    name: core::ptr::null_mut(),
                    buffer: core::ptr::null_mut(),
                    buffer_size: 0,
                    write_offset: 0,
                    read_offset: 0,
                    flags: RttMode::NoBlockSkip as u32,
                }; U];

                // Use manual iteration to be const compatible (const Rust is quite limited)
                let mut i = 0;
                while i < U {
                    let buffer = &mut up_buffers[i];
                    buffers[i].name = buffer.name.as_ptr();
                    buffers[i].buffer = buffer.buffer.as_mut_ptr();
                    buffers[i].buffer_size = buffer.buffer.len() as u32;
                    buffers[i].flags = buffer.mode as u32;
                    i += 1;
                }

                buffers
            },
            down_buffers: {
                let mut buffers = [BufferDown {
                    name: b"\0".as_ptr(),
                    buffer: core::ptr::null_mut(),
                    buffer_size: 0,
                    write_offset: 0,
                    read_offset: 0,
                    flags: RttMode::NoBlockSkip as u32,
                }; D];

                // Use manual iteration to be const compatible (const Rust is quite limited)
                let mut i = 0;
                while i < D {
                    let buffer = &mut down_buffers[i];
                    buffers[i].name = buffer.name.as_ptr();
                    buffers[i].buffer = buffer.buffer.as_mut_ptr();
                    buffers[i].buffer_size = buffer.buffer.len() as u32;
                    buffers[i].flags = buffer.mode as u32;
                    i += 1;
                }

                buffers
            },
        }
    }
}
```

And then we write some code to write to the up buffers. The code is directly ported from `SEGGER_RTT.c`. Note that all access to `RttControlBlock` are made through a raw pointer, because volatile writes are not compatible with normal Rust references.

```rust collapse
#[inline(always)]
pub fn dmb() {
    unsafe { asm!("dmb", options(nostack, preserves_flags)) }
}

impl<const U: usize, const D: usize> RttControlBlock<U, D> {
        unsafe fn write_unchecked(channel: *mut BufferUp, data: &[u8]) {
        unsafe {
            let write_offset =
                (&raw mut (*channel).write_offset).read_volatile();
            let remaining = ((*channel).buffer_size - write_offset) as usize;

            if remaining > data.len() {
                // all data fits before wrap around
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (*channel).buffer.add(write_offset as usize),
                    data.len(),
                );

                dmb();
                (&raw mut (*channel).write_offset)
                    .write_volatile(write_offset + data.len() as u32);
            } else {
                // We reach the end of the buffer, so need to wrap around
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (*channel).buffer.add(write_offset as usize),
                    remaining,
                );

                let data = &data[remaining..];
                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (*channel).buffer,
                    data.len(),
                );

                dmb();
                (&raw mut (*channel).write_offset)
                    .write_volatile(data.len() as u32);
            }
        }
    }

    unsafe fn write_blocking(channel: *mut BufferUp, data: &[u8]) -> usize {
        unsafe {
            // Write data to buffer and handle wrap-around if necessary
            let mut write_offset =
                (&raw mut (*channel).write_offset).read_volatile();
            let mut data = data;
            loop {
                // May be changed by host (debug probe) in the meantime
                let read_offset =
                    (&raw mut (*channel).read_offset).read_volatile();

                let available = if read_offset > write_offset {
                    read_offset - write_offset - 1
                } else {
                    (*channel).buffer_size - (write_offset - read_offset + 1)
                };

                let to_write = available
                    .min((*channel).buffer_size - write_offset)
                    .min(data.len() as u32);

                core::ptr::copy_nonoverlapping(
                    data.as_ptr(),
                    (*channel).buffer.add(write_offset as usize),
                    to_write as usize,
                );
                write_offset += to_write;
                data = &data[to_write as usize..];
                if write_offset == (*channel).buffer_size {
                    write_offset = 0;
                }

                dmb();
                (&raw mut (*channel).write_offset).write_volatile(write_offset);

                if data.len() == 0 {
                    break;
                }
            }
        }

        data.len()
    }

    pub unsafe fn write(cb: *mut Self, channel: usize, data: &[u8]) -> usize {
        unsafe {
            let channel = &raw mut (*cb).up_buffers[channel];

            // Read flags volatile, the RTT viewer may change it.
            let mode = (&raw const (*channel).flags).read_volatile();

            match mode & 0b11 {
                // NoBlockSkip
                0 => {
                    let available = Self::available_space(channel);
                    if (available as usize) < data.len() {
                        return 0;
                    }
                    Self::write_unchecked(channel, data);
                    data.len()
                }
                // NoBlockTrim
                1 => {
                    let available = Self::available_space(channel);
                    let written = if (available as usize) < data.len() {
                        available as usize
                    } else {
                        data.len()
                    };
                    Self::write_unchecked(channel, &data[..written]);
                    written
                }
                // BlockIfFifoFull
                2 => Self::write_blocking(channel, data),
                _ => 0,
            }
        }
    }
}
```

Another important thing to note is that we need to add a `DMB` instruction between each `copy_nonoverlapping` into the buffer and its subsequent `write_offset` volatile write to ensure proper memory ordering.

The ARM-Mv6 architecture estipulates that normal memory (like RAM, and no MMIO) have weak memory ordering, which means that, for example, the CPU or RAM bus is allowed to buffer and delay writes, and those pending writes may be commited to memory in no particular order. That is a problem for our ring buffer, we need to ensure that `write_offset` only increments *after* the the ring buffer content updates, at least from the perpective of the debugger peripheral.

To ensure that, we can use the `DMB` instruction[^arm-memory-barriers]. This instruction tells the system to ensure that any store operation executed before the instruction becomes observable before any other store executed after the instruction. That menas that if the debugger peripheral observes the updated value of `write_offset`, it will never then observes the ring buffer content partally updated.

Also, the `asm!` block within `fn dmb()` ensures that the compiler itself does not omit or reorder the `copy_nonoverlapping` past the volatile write, as the compiler assumes that the `asm` block, if its doesn't have the [`nomem` or `readonly` option][inline-asm]), may observe memory or do some kind of syncronization (our case) .

[inline-asm]: https://doc.rust-lang.org/reference/inline-assembly.html#options

[^arm-memory-barriers]: See section A3.7.3 of ARM v6-M Architecture Reference Manual for more info and other related instructions.

To make writing to the Rtt safe, we can create a safe abstraction over it:

```rust
pub struct Rtt<const U: usize, const D: usize>(
    Mutex<*mut RttControlBlock<U, D>>,
);

unsafe impl<const U: usize, const D: usize> Send for Rtt<U, D> {}
unsafe impl<const U: usize, const D: usize> Sync for Rtt<U, D> {}

impl<const U: usize, const D: usize> Rtt<U, D> {
    pub const unsafe fn new(cb: *mut RttControlBlock<U, D>) -> Self {
        Self(Mutex::new(cb))
    }

    pub fn lock<'a>(&self, t: &'a mut CriticalSection) -> RttMut<'a, U, D> {
        let cb = *self.0.access(t);
        RttMut {
            cb,
            _lt: PhantomData,
        }
    }

    pub fn write(&self, channel: usize, data: &[u8]) -> usize {
        critical_section(|t| self.lock(t).write(channel, data))
    }

    pub fn write_str(&self, channel: usize, data: &str) -> usize {
        critical_section(|t| self.lock(t).write_str(channel, data))
    }
}

pub struct RttMut<'a, const U: usize, const D: usize> {
    cb: *mut RttControlBlock<U, D>,
    _lt: PhantomData<&'a mut RttControlBlock<U, D>>,
}
impl<'a, const U: usize, const D: usize> RttMut<'a, U, D> {
    pub fn write(&mut self, channel: usize, data: &[u8]) -> usize {
        unsafe { RttControlBlock::write(self.cb, channel, data) }
    }

    pub fn write_str(&mut self, channel: usize, data: &str) -> usize {
        self.write(channel, data.as_bytes())
    }
}
```

The interface is split into a `Rtt` and `RttMut`, where `Rtt` is a shared type, and `RttMut` is the locked unshared version.

Then application code can instantiate the RTT as such:


```rust
#[used]
#[unsafe(no_mangle)]
static mut _SEGGER_RTT: RttControlBlock<1, 0> = const {
    static mut UP_BUFFER: [u8; 1024] = [0; 1024];
    // SAFETY: UP_BUFFER is local to this const block.
    let up_buffer = Buffer {
        name: c"logs",
        buffer: unsafe { &mut *&raw mut UP_BUFFER },
        mode: RttMode::NoBlockSkip,
    };

    RttControlBlock::initialized([up_buffer], [])
};

static RTT: Rtt<1, 0> = unsafe { Rtt::new(&raw mut _SEGGER_RTT) };
```

But that is too much boiler plate and unsafety for application level code. Fortunatelly, we can use Rust macros to solve that. Rust macros are similar to macros in languages like C, where it receive as input a arbitrary list of tokens, and output arbitrary code. The difference is that in Rust macros are in some angle a lot more powerful (procedural macros allows running a actual Rust program to generate the macro output), and in other angle a lot more limited (Rust code must be syntatically valid before macro expansion, macro output must be syntatically valid by itself, the grammar limits where macros can be used, etc.).

There are two ways to implement a macro: procedural macros, which requires writing a dynamically library that the compiler loads at runtime, or a declarative macro, using the `macro_rules!` macro. Declarative macros are less powerful, but a lot easier to write.

Below is the declarative macro I wrote for instantiating the `RttControlBlock`, exposing only its `Rtt` safe wrapper.

```rust
#[macro_export]
macro_rules! rtt {
    ($name:ident,
        up: [$($up_name:literal: $up_size:literal $($up_mode:expr)?),*],
        down: [$($down_name:literal: $down_size:literal $($down_mode:expr)?),*]
    ) => {
        static $name: $crate::rtt::Rtt<
            { <[usize]>::len(&[$($up_size),*]) },
            { <[usize]>::len(&[$($down_size),*]) }
        > = const {
            #[used]
            #[unsafe(no_mangle)]
            static mut _SEGGER_RTT: $crate::rtt::RttControlBlock<
                { <[usize]>::len(&[$($up_size),*]) },
                { <[usize]>::len(&[$($down_size),*]) }
            > = const {
                let up_buffers = [
                    $(
                        const {
                            assert!($up_size >= 2, "ring buffer needs at least 2 bytes");
                            static mut BUFFER: [u8; $up_size] = [0; $up_size];
                            $crate::rtt::Buffer {
                                name: $up_name,
                                buffer: unsafe { (*&raw mut BUFFER).as_mut_slice() },
                                mode: [$($up_mode,)? $crate::rtt::RttMode::NoBlockTrim][0],
                            }
                        }
                    ),*
                ];
                let down_buffers = [
                    $(
                        const {
                            // The ring buffer needs at two bytes.
                            assert!($down_size >= 2, "ring buffer needs at least 2 bytes");
                            static mut BUFFER: [u8; $down_size] = [0; $down_size];
                            Buffer {
                                name: $down_name,
                                buffer: unsafe { (*&raw mut BUFFER).as_mut_slice() },
                                mode: [$($down_mode,)? $crate::rtt::RttMode::NoBlockTrim][0],
                            }
                        }
                    ),*
                ];

                $crate::rtt::RttControlBlock::initialized(up_buffers, down_buffers)
            };

            unsafe { $crate::rtt::Rtt::new(&raw mut _SEGGER_RTT) }
        };
    };
}
```

Then our application code became just:

```rust
use pic32cm6408pl10_hal::rtt_inst;

rtt_inst!(RTT, up: [c"logs": 1024], down: []);

fn main() {
    RTT.write_str("Hello World!");
}
```

For the curious, the macro invokation above would expand to the following Rust code at compile time:

```rust
static RTT: pic32cm6408pl10_hal::rtt::Rtt<
    { <[usize]>::len(&[1024]) },
    { <[usize]>::len(&[]) },
> = const {
    #[used]
    #[unsafe(no_mangle)]
    static mut _SEGGER_RTT: pic32cm6408pl10_hal::rtt::RttControlBlock<
        { <[usize]>::len(&[1024]) },
        { <[usize]>::len(&[]) },
    > = {
        let up_buffers = [{
            assert!(1024 >= 2, "ring buffer needs at least 2 bytes");
            static mut BUFFER: [u8; 1024] = [0; 1024];
            pic32cm6408pl10_hal::rtt::Buffer {
                name: c"logs",
                buffer: unsafe { (*&raw mut BUFFER).as_mut_slice() },
                mode: [pic32cm6408pl10_hal::rtt::RttMode::NoBlockTrim][0],
            }
        }];
        let down_buffers = [];
        pic32cm6408pl10_hal::rtt::RttControlBlock::initialized(
            up_buffers,
            down_buffers,
        )
    };
    unsafe { pic32cm6408pl10_hal::rtt::Rtt::new(&raw mut _SEGGER_RTT) }
};
```

Another think we can do is hook `core::fmt` into it. For that we just need to implement the trait `core::fmt::Write` for our `Rtt` type[^rtt-ref]:

[^rtt-ref]: We actually need implement it for `&Rtt` instead of `Rtt`, because the 

```rust
impl<const U: usize, const D: usize> core::fmt::Write for &Rtt<U, D> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        Rtt::write_str(*self, 0, s);
        Ok(())
    }

    fn write_fmt(
        &mut self,
        args: core::fmt::Arguments<'_>,
    ) -> core::fmt::Result {
        critical_section(|f| {
            let mut rtt = self.lock(f);
            rtt.write_fmt(args)
        })
    }
}
impl<const U: usize, const D: usize> core::fmt::Write for RttMut<'_, U, D> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        RttMut::write_str(self, 0, s);
        Ok(())
    }
}
```

Then we can use the `write!` or `writeln!` macro to write formatted output, for example:

```rust
#[unsafe(no_mangle)]
extern "C" fn main() {
    // ...
    loop {
        toggle = !toggle;
        set_led0(port, toggle);
        _ = writeln!(&RTT, "Led {}", if toggle { "On" } else { "Off" });

        // ...
    }
}
```

Note that we only implemented `core::fmt::Write` to RTT channel 0. We could add some intermediate types like `RttChannel` and then do `write!(RTT.channel(0), "...")` or something, but it would add too much boiler plate code for this post, what we implemented is already enough for our needs.

Now we can flash our firmware on our device, connect a RTT viewer to it, and read the logs!

probe-rs offers a easy way of doing that by just running `probe-rs run <path-to-elf-file>`. It will flash the firmware, get the RTT control block address from the `_SEGGER_RTT` symbol, using the debugger to detect the control block, then start reading the firmware.

We can also configure cargo to execute `probe-rs run` on `cargo run`, so we can run our firmware in our device the same way we run a Rust program on the host machine:

```toml
[target.thumbv6m-none-eabi]
rustflags = [
    "-C", "link-arg=-Tlinker.ld",
]
runner = 'probe-rs run --chip pic32cm6408pl10048'
```

If we run `cargo run` now:

<!-- TODO: Add video here of the pic32 blincking in sync with the terminal -->

We can I also use `probe-rs attach --scan-region ram` to attach to read the rtt
log without flashing the device, or `probe-rs attach --list-rtt` to inspect the control block structure. 

Because we are already here, we can also add support from reading data from the RTT:

```rust
impl<const U: usize, const D: usize> RttControlBlock<U, D> {
    pub unsafe fn read(cb: *mut Self, channel: usize, out: &mut [u8]) -> usize {
        unsafe {
            let channel = &raw mut (*cb).down_buffers[channel];

            let mut read_offset =
                (&raw mut (*channel).read_offset).read_volatile();
            let write_offset =
                (&raw mut (*channel).write_offset).read_volatile();

            dmb();

            let mut bytes_read = 0;

            // Read from current read position to wrap-around of buffer, first
            if read_offset > write_offset {
                let remain = ((*channel).buffer_size - read_offset)
                    .min((*channel).buffer_size);
                core::ptr::copy_nonoverlapping(
                    (*channel).buffer.add(read_offset as usize),
                    out.as_mut_ptr(),
                    remain as usize,
                );
                bytes_read += remain as usize;
                read_offset += remain;

                if read_offset == (*channel).buffer_size {
                    read_offset = 0;
                }
            }

            let remain =
                (write_offset - read_offset).min((*channel).buffer_size);

            if remain > 0 {
                core::ptr::copy_nonoverlapping(
                    (*channel).buffer.add(read_offset as usize),
                    out.as_mut_ptr().add(bytes_read),
                    remain as usize,
                );
            }

            bytes_read += remain as usize;
            read_offset += remain;

            if bytes_read > 0 {
                dmb();
                (&raw mut (*channel).read_offset).write_volatile(read_offset);
            }

            bytes_read
        }
    }
}


impl<const U: usize, const D: usize> Rtt<U, D> {
    pub fn read(&self, channel: usize, out: &mut [u8]) -> usize {
        critical_section(|t| self.lock(t).read(channel, out))
    }
}

impl<'a, const U: usize, const D: usize> RttMut<'a, U, D> {
    pub fn read(&self, channel: usize, out: &mut [u8]) -> usize {
        unsafe { RttControlBlock::read(self.cb, channel, out) }
    }
}
```

Here also call `dmb()` between reading the buffer and updating `read_offset`, so the reads complete before the debugger peripheral reads the new value of `read_offset` and update to the ring buffer[^not-sure-about-that].

[^not-sure-about-that]: I am not sure if this is really necessary, the reference `RTT_Read` code by SEGGER does not run a DMB instructions, as it does in RTT_Write. But I could not find a justificative for that on the ARMv6-M Architecture Manual, there is not diferention between read and writes in its memory model description, althouth it mentioned cache coherency a lot, but I do not fully understand the concept.

And then we can write some short demo in our main function:

```rust
rtt_inst!(RTT, up: [c"logs": 1024], down: [c"cmds": 32]);

#[unsafe(no_mangle)]
extern "C" fn main() {
    // ...
    let mut buffer = [0; 16];
    let mut buffer_len = 0;

    loop {
        toggle = !toggle;
        set_led0(port, toggle);
        _ = writeln!(&RTT, "Led {}", if toggle { "On" } else { "Off" });
        
        buffer_len += RTT.read(0, &mut buffer[buffer_len..]);
        match &buffer[..buffer_len] {
            b"halt\n" => loop {},
            b"hello\n" => println!("world!"),
            _ => {}
        }
        if let Some(i) = buffer[..buffer_len].iter().position(|&x| x == b'\n') {
            buffer.copy_within(i + 1..buffer_len, 0);
            buffer_len -= i + 1;
        }

        // ...
    }
}
```

<!-- TODO: video of cmds being send to the device -->

## SERCOM's UART Serial

Another way to do serial communication, which is available in most microcontroller, is via a dedicated Serial peripheral. This is what you use for communicating with other devices in a board (you normally would never use RTT for that).

The PIC32CM PL10 have the SERCOM peripheral for serial communication. We configure this peripheral to use one of the following serial communication protocols:

- Inter-Integrated Circuit (I2C) two-wire serial interface: consists of master driven clock signal and bi-directinal data signal (half-duplex). Commonly used for interfacing with small sensors.
- Serial Peripheral Interface (SPI): consists of 3 wires, a master driven clock signal, a master to slave data signal, and a slave to master data signal (full-duplex). Commonly used to interface with more complicated peripherals, like a SD Card and radios.
- Universal Synchronous/Asynchronous Receiver/Transmitter (USART): consists mainly of two wires, a transmit signal and a receive signal (full-duplex), possibly with a clock signal (synchronous) or, more commonly, with no clock signal (asynchronous). Commonly used for simpler and less critical serial communication, like for a human-machine interface.

Here we will the UART protocol (here USART with no clock signal) for communication. To read the UART from a host machine you commonly need a UART to USB converter, but many devkits already have one in its builtin debugging interface, as my PIC32CM PL10 Curiosity Nano Evaluation have. 

We have two SERCOM peripherals: SERCOM0 and SERCOM1. The first one has support for the three protocols, while the second does not support I2C. We will use SERCOM1, as that is the one that is connected with the serial debugging interface in my board.

For the SERCOM1 to work we not to configure 4 things:
- Enable SERCOM1_APB clock in MCLK.
- Enable and configure a clock signal generator within GCLK, and connect it to SERCOM1.
- Configure PORT pins as SERCOM1 pins. 
- Configure the many parameters of the SERCOM1 peripheral as a UART.

From the last post, we already have the abstractions for MCLK and PORT, which we can use as is. We need to now create the SERCOM and GCLK abstractions:

```rust collapse
/// Interface for the GCLK Peripheral.
pub struct GCLK(());
impl GCLK {
    /// Create a new `GCLK`.
    ///
    /// # Safety
    ///
    /// This method should only be called if no other instance of `GCLK` exists.
    pub unsafe fn steal() -> Self {
        Self(())
    }

    /// SAFETY: The return pointer points to MMIO, therefore the pointer (and
    /// any derivative) can never be cast to a reference, and only volatile
    /// reads and writes are allowed on it.
    const fn ptr(&mut self) -> *mut GCLKRegisterBlock {
        0x40001c00 as *mut GCLKRegisterBlock
    }

    pub fn set_generator_config(
        &mut self,
        generator_index: usize,
        config: GclkGeneratorConfig,
    ) {
        unsafe {
            let genctrl = &raw mut (*self.ptr()).genctrl[generator_index];
            let idc = (!config.divsel) && (config.division_factor & 0b1) == 1;
            let value = (config.division_factor as u32) << 16
                | (config.run_in_standby as u32 & 0b1) << 13
                | (config.divsel as u32 & 0b1) << 12
                | (config.output_enable as u32 & 0b1) << 11
                | (config.output_off_value as u32 & 0b1) << 10
                | (idc as u32 & 0b1) << 9
                | (config.enable as u32 & 0b1) << 8
                | (config.clock_source as u32 & 0x1f);
            genctrl.write_volatile(value);

            // wait for synchronization
            let syncbusy = &raw mut (*self.ptr()).syncbusy;
            let bit = 1u32 << (2 + generator_index);
            while syncbusy.read_volatile() & bit != 0 {}
        }
    }

    pub fn set_peripheral_channel_config(
        &mut self,
        peripheral: GclkPeripheral,
        enable: bool,
        generator_selection: usize,
    ) {
        unsafe {
            let pchctrl = &raw mut (*self.ptr()).pchctrl[peripheral as usize];
            let enable_bit = 1 << 6;

            let mut value = pchctrl.read_volatile();

            // first disable
            if (value & enable_bit) != 0 {
                value &= !enable_bit;
                pchctrl.write_volatile(value);

                // wait for synchronization
                while (pchctrl.read_volatile() & enable_bit) != 0 {}
            }

            // then update generator_selection
            value = value & 0xf0 | (generator_selection as u32 & 0xf);
            pchctrl.write_volatile(value);

            // then enable the generator
            if enable {
                value |= enable_bit;
                pchctrl.write_volatile(value);

                // wait for synchronization
                while ((pchctrl.read_volatile() & enable_bit) != 0) != enable {}
            }
        }
    }
}

#[repr(C)]
struct GCLKRegisterBlock {
    _reserved: u32,
    syncbusy: u32,
    _reserved1: [u32; 6],
    genctrl: [u32; 4],
    _reserved2: [u32; 20],
    pchctrl: [u32; 13],
}

pub enum GclkClockSource {
    Oschf = 0,
    GclkInputPin = 1,
    GclkGenerator1 = 2,
    Osc32K = 3,
    Xosc32K = 4,
}

pub enum GclkPeripheral {
    Eic = 0,
    EvsysChannel0 = 1,
    EvsysChannel1 = 2,
    EvsysChannel2 = 3,
    EvsysChannel3 = 4,
    EvsysSercom0Slow = 5,
    EvsysSercom0Core = 6,
    EvsysSercom1Core = 8,
    Tc0Tc1 = 9,
    Tc2 = 10,
    Tcc0 = 11,
    Ccl = 12,
}

pub struct GclkGeneratorConfig {
    pub division_factor: u16,
    pub run_in_standby: bool,
    pub divsel: bool,
    pub output_enable: bool,
    pub output_off_value: bool,
    pub enable: bool,
    pub clock_source: GclkClockSource,
}
```

```rust collapse
/// Interface the SERCON<X> Peripheral
pub struct SERCOM<const X: usize>(());
impl<const X: usize> SERCOM<X> {
    /// Create a new `PORT`.
    ///
    /// # Safety
    ///
    /// This method should only be called if no other instance of `SERCOM`
    /// exists. This method should only be called for X=0 or X=1.
    pub unsafe fn steal() -> Self {
        Self(())
    }

    /// SAFETY: The return pointer points to MMIO, therefore the pointer (and
    /// any derivative) can never be cast to a reference, and only volatile
    /// reads and writes are allowed on it.
    const fn ptr(&mut self) -> *mut SERCOMRegisterBlock {
        (0x42000400 + 0x400 * X) as *mut SERCOMRegisterBlock
    }

    pub fn config_as_usart(mut self, config: UsartConfig) -> SercomUsart<X> {
        unsafe {
            let ctrla = &raw mut (*self.ptr()).ctrla;
            let syncbusy = &raw mut (*self.ptr()).syncbusy;
            let enable_bit = 1u32 << 1;
            let mut ctrla_value = ctrla.read_volatile();

            // disable usart
            if ctrla_value & enable_bit != 0 {
                ctrla_value &= !enable_bit;
                ctrla.write_volatile(ctrla_value);

                // wait for ENABLE synchronization
                while syncbusy.read_volatile() & 0b10 != 0 {}
            }

            // configure

            ctrla_value = (config.data_order as u32 & 0b1) << 30
                | (config.clock_polarity as u32 & 0b1) << 29
                | (config.communication_mode as u32 & 0b1) << 28
                | (config.frame_format as u32 & 0xf) << 24
                | (config.sample_adjustment as u32 & 0x3) << 22
                | (config.receive_pin as u32 & 0x3) << 20
                | (config.transmit_pin as u32 & 0x3) << 16
                | (config.sample_rate as u32 & 0x7) << 13
                | (config.immediate_overflow as u32 & 0x1) << 8
                | (config.run_in_standby as u32 & 0x1) << 7
                | (config.clock_source as u32 & 0x3) << 2
                // keep disabled
                | (false as u32 & 0x1) << 1;
            ctrla.write_volatile(ctrla_value);

            ctrla.write_volatile(ctrla_value);

            let ctrlb = &raw mut (*self.ptr()).ctrlb;
            let value = (config.lincmd as u32 & 0b11) << 24
                | (config.receiver_enable as u32 & 0b1) << 17
                | (config.transmitter_enable as u32 & 0b1) << 16
                | (config.parity_mode as u32 & 0b1) << 13
                | (config.encoding_format as u32 & 0b1) << 10
                | (config.start_of_frame_detection as u32 & 0b1) << 9
                | (config.collision_detection as u32 & 0b1) << 8
                | (config.stop_bits as u32 & 0b1) << 6
                | (config.character_size as u32 & 0x7);
            ctrlb.write_volatile(value);

            let ctrlc = &raw mut (*self.ptr()).ctrlc;
            let value = (config.lin_host_header_delay as u32 & 0b11) << 10
                | (config.lin_host_break_len as u32 & 0b11) << 8
                | (config.guard_time as u32 & 0x7);
            ctrlc.write_volatile(value);

            let baud = &raw mut (*self.ptr()).baud;
            baud.write_volatile(config.baud);

            let rxpl = &raw mut (*self.ptr()).rxpl;
            rxpl.write_volatile(config.receive_pulse_len);

            // enable usart
            if config.enable {
                ctrla_value |= enable_bit;
                ctrla.write_volatile(ctrla_value);

                // wait for ENABLE synchronization
                while syncbusy.read_volatile() & 0b10 != 0 {}
            }
        }
        SercomUsart(())
    }
}

pub struct SercomUsart<const X: usize>(());
impl<const X: usize> SercomUsart<X> {
    /// SAFETY: The return pointer points to MMIO, therefore the pointer (and
    /// any derivative) can never be cast to a reference, and only volatile
    /// reads and writes are allowed on it.
    const fn ptr(&mut self) -> *mut SERCOMRegisterBlock {
        (0x42000400 + 0x400 * X) as *mut SERCOMRegisterBlock
    }

    pub fn reset(mut self) -> SERCOM<X> {
        unsafe {
            let ctrl_a = &raw mut (*self.ptr()).ctrla;
            let syncbusy = &raw mut (*self.ptr()).syncbusy;
            // resets all registers (except DBGCTRL)
            ctrl_a.write_volatile(0x1);

            // wait for SW synchronization
            while syncbusy.read_volatile() & 0b1 != 0 {}
        }
        SERCOM(())
    }

    pub fn receive(&mut self, buffer: &mut [u8]) -> Result<usize, UartError> {
        unsafe {
            let data = &raw mut (*self.ptr()).data;
            let status = &raw mut (*self.ptr()).status;
            let intflag = &raw mut (*self.ptr()).intflag;
            let rxc = 1 << UsartFlag::ReceiveComplete as u8;

            let mut read = 0;

            let check_err = |read| {
                let status_value = status.read_volatile();
                status.write_volatile(0xff);
                if status_value & 0x7 != 0 {
                    return Err(UartError {
                        bytes_receive: read,
                        status: status_value,
                    });
                }
                Ok(())
            };

            for x in buffer.iter_mut() {
                let mut flags;
                loop {
                    flags = intflag.read_volatile();
                    if flags & rxc != 0 {
                        break;
                    }
                    check_err(read)?;
                }

                let value = data.read_volatile();
                *x = value as u8;
                read += 1;
            }
            check_err(read)?;

            Ok(read)
        }
    }

    pub fn transmit(&mut self, buffer: &[u8]) -> usize {
        unsafe {
            let data = &raw mut (*self.ptr()).data;
            let intflag = &raw mut (*self.ptr()).intflag;
            let dre = 1 << UsartFlag::DataRegisterEmpty as u8;

            let mut written = 0;

            for x in buffer.iter() {
                let mut flags;
                loop {
                    flags = intflag.read_volatile();
                    if flags & dre != 0 {
                        break;
                    }
                }

                data.write_volatile(*x as u16);
                written += 1;
            }

            written
        }
    }
}

#[repr(C)]
struct SERCOMRegisterBlock {
    ctrla: u32,
    ctrlb: u32,
    ctrlc: u32,
    baud: u16,
    rxpl: u8,
    _reserved: u8,
    _reserved_1: u32,
    intenclr: u8,
    _reserved_2: u8,
    intenset: u8,
    _reserved_3: u8,
    intflag: u8,
    _reserved_4: u8,
    status: u16,
    syncbusy: u32,
    reserved_5: u32,
    addr: u32,
    data: u16,
    reserved_7: u16,
    reserved_8: u32,
    dbgctrl: u32,
}

#[derive(Clone, Copy)]
pub enum UsartClk {
    External = 0,
    Internal = 1,
}

#[derive(Clone, Copy)]
pub enum UsartCommunicationMode {
    Asynchronous = 0,
    Synchronous = 1,
}

pub struct UsartConfig {
    // CTRLB
    clock_source: UsartClk,
    data_order: DataOrder, // 0=MSB, 1=LSB
    clock_polarity: u8,    // 0=IDLE_LOW 1=IDLE_HIGH
    communication_mode: UsartCommunicationMode, // 0=ASYNC, 1=SYNC
    // 0=USART_FRAME_NO_PARITY
    // 1=USART_FRAME_WITH_PARITY
    // 2=USART_FRAME_LINBRKGEN
    // 4=USART_FRAME_AUTO_BAUD_NO_PARITY
    // 5=USART_FRAME_AUTO_BAUD_WITH_PARITY
    frame_format: u8,
    // 0=ADJ0 (16x Over-sampling=7-8-9; 8x Over-sampling=3-4-5)
    // 1=ADJ1 (16x Over-sampling=9-10-11; 8x Over-sampling=4-5-6)
    // 2=ADJ2 (16x Over-sampling=11-12-13; 8x Over-sampling=5-6-7)
    // 3=ADJ3 (16x Over-sampling=13-14-15; 8x Over-sampling=6-7-8)
    sample_adjustment: u8,
    // MUX0 to MUX3
    receive_pin: ReceivePinout,
    // MUX0 to MUX3
    transmit_pin: TransmitPinout,
    // 0=16X_ARITHMETIC 16x over-sampling using arithmetic baud rate generation
    // 1=16X_FRACTIONAL 16x over-sampling using fractional baud rate generation
    // 2=8X_ARITHMETIC 8x over-sampling using arithmetic baud rate generation
    // 3=8X_FRACTIONAL 8x over-sampling using fractional baud rate generation
    // 4=3X_ARITHMETIC 3x over-sampling using arithmetic baud rate generation
    sample_rate: u8,
    immediate_overflow: bool, //0=?? 1=imediatelly buffer overflow notification
    run_in_standby: bool,     // true=yes, usart operation in standvby mode
    enable: bool,

    // CTRLB

    // 0x0=NONE
    // 0x1=SOFTWARE_CONTROL_TRANSMIT_CMD
    // 0x2=AUTO_TRANSMIT_CMD 
    lincmd: u8,
    receiver_enable: bool,          // 0=disabled 1=enable
    transmitter_enable: bool,       // 0=disabled 1=enabled
    parity_mode: bool,              // 0=even, 1=odd
    encoding_format: bool,          // 0=not encoded 1=IrDA encoded
    start_of_frame_detection: bool, // 0=disabled 1=enable
    collision_detection: bool,      // 0=disabled 1=enable
    stop_bits: StopBits,
    // 0x0 8_BIT 8-bits character
    // 0x1 9_BIT 9-bits character
    // 0x5 5_BIT 5-bits character
    // 0x6 6_BIT 6-bits character
    // 0x7 7_BIT 7-bits character
    character_size: CharacterSize,

    // CTRLC

    // 0x0=1_BIT_TIME
    // 0x1=4_BIT_TIME
    // 0x2=8_BIT_TIME
    // 0x3=14_BIT_TIME
    lin_host_header_delay: u8,
    // 0x0 13_BIT_TIME The break field transmission is 13 bit times
    // 0x1 17_BIT_TIME The break field transmission is 17 bit times
    // 0x2 21_BIT_TIME The break field transmission is 21 bit times
    // 0x3 26_BIT_TIME The break field transmission is 26 bit times
    lin_host_break_len: u8,
    // 0 to 7 bit times
    guard_time: u8,

    // BAUD
    baud: u16,

    // RXPL
    // minimum IrDA pulse: (rxpl + 1) * SE_per
    receive_pulse_len: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CharacterSize {
    Five = 5,
    Six = 6,
    Seven = 7,
    Eight = 0,
    Nine = 1,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StopBits {
    One = 0,
    Two = 1,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParityCheck {
    None = 2,
    Even = 0,
    Odd = 1,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DataOrder {
    MsbFirst = 0,
    LsbFirst = 1,
}

pub enum ReceivePinout {
    Pad0 = 0,
    Pad1 = 1,
    Pad2 = 2,
    Pad3 = 3,
}

pub enum TransmitPinout {
    Pad0TxPad1Xck = 0,
    Pad2TxPad3Xck = 1,
    Pad0TxPad2RtsPad3Cts = 2,
    Pad0TxPad1XckPad2Rts = 3,
}

pub enum UsartFlag {
    DataRegisterEmpty = 0,
    TransmitComplete = 1,
    ReceiveComplete = 2,
    ReceiveStart = 3,
    CtsChange = 4,
    ReceiveBreak = 5,
    Error = 7,
}

pub struct UartError {
    /// Number of bytes sucessfully receieved in the buffer.
    pub bytes_receive: usize,

    /// The value of the STATUS register at the moment of error detection. Only
    /// bits from 0, 1 and 2 indicate a reception error.
    ///
    /// | Bit | Description |
    /// | -- | -- |
    /// | 0 | Parity Error |
    /// | 1 | Frame Error |
    /// | 2 | Buffer Overflow Error |
    /// | 3 | Clear to Send |
    /// | 4 | Inconsistent Sync Field |
    /// | 5 | Collision detected |
    /// | 6 | Transmitter Empty |
    pub status: u16,
}

impl UsartConfig {
    pub const fn uart(
        baud: u16,
        data_order: DataOrder,
        bits: CharacterSize,
        stop_bits: StopBits,
        parity_check: ParityCheck,
        receive_pin: ReceivePinout,
        transmit_pin: TransmitPinout,
    ) -> UsartConfig {
        UsartConfig {
            clock_source: UsartClk::Internal,
            data_order,
            clock_polarity: 0,
            communication_mode: UsartCommunicationMode::Asynchronous,
            frame_format: !matches!(parity_check, ParityCheck::None) as u8,
            sample_adjustment: 0,
            receive_pin,
            transmit_pin,
            sample_rate: 0,
            immediate_overflow: false,
            run_in_standby: false,
            enable: true,
            lincmd: 0,
            receiver_enable: true,
            transmitter_enable: true,
            parity_mode: matches!(parity_check, ParityCheck::Odd),
            encoding_format: false,
            start_of_frame_detection: false,
            collision_detection: false,
            stop_bits,
            character_size: bits,
            lin_host_header_delay: 0,
            lin_host_break_len: 0,
            guard_time: 0,
            baud,
            receive_pulse_len: 0,
        }
    }
}
```

Then in the application we configure the UART. The UART protocol is an very simple, but also very non-standardized, so there are a lot parameters to tweak. Here we will go with one common, PC compatible, configuration: baud rate (you can think this as the clock frequency) as 115200 Hz, first bit is the LSB, 8-bits per character, 1 stop bit, no parity check.

I will not enter in detail on how the SERCOM peripheral work, but below we configure PB00 and PB01 as Pad0 and Pad1 of the SERCOM1 peripheral, then we enable SERCOM1_APB clock, then we configure the generator 2 of the GCLK peripheral with the proper frequency divider for our desired baudrate, then we configure the SERCOM with the parameters I describe above.

```rust
const UART_TX: PortPin = PortPin::PB00;
const UART_RX: PortPin = PortPin::PB01;

fn config_uart(
    port: &mut PORT,
    mclk: &mut MCLK,
    gclk: &mut GCLK,
    sercom: SERCOM<1>,
) -> SercomUsart<1> {
    port.set_pin_config(
        UART_TX,
        PortPinConfig {
            peripheral_multiplexer: true,
            input_buffer_enable: false,
            pull_enable: false,
            slew_rate_limit: false,
        },
    );
    port.set_pin_config(
        UART_RX,
        PortPinConfig {
            peripheral_multiplexer: true,
            input_buffer_enable: true,
            pull_enable: false,
            slew_rate_limit: false,
        },
    );

    port.set_pin_mux(UART_TX, 3); // Function D, Pad0
    port.set_pin_mux(UART_RX, 3); // Function D, Pad1

    mclk.enable_peripheral_clock(MclkPeripheral::Sercom1Apb, true);

    // OSCHF=4Mhz, <-- default
    // fBAUD=115.2 kHz <-- target
    //
    // From 10.6.2 and 28.4.2.1
    // fref = f_GEN[2] = OSCHF / DIV
    // fBAUD = fref / 16 * (1 - BAUD/65536)
    // => BAUD = 65536 * (1 - 16 * fBAUD / fref)
    // => BAUD = 65536 * (1 - 16 * 115200 / (4MHz / DIV) )
    // => BAUD = 65536 * (1 - DIV * 288/625), DIV != 0
    // => 0 < DIV < 2
    // | DIV | BAUDRATE   | % 1    |
    // | 1   | 35337.0112 | 0.0112 |
    // | 2   | 5138.0224  | 0.0448 |
    // DIV=1, BAUDRATE=35337
    // fref = 4MHz/1 = 4MHz
    // fBAUD = 4MHz/16 * (1 - 35337/65536) = 115200.04 Hz (3 ppm of error)

    let (div, baud) = const {
        let oschf: f64 = 4e6;
        let fbaud = 115200.0;

        let mut best = (f64::INFINITY, u32::MAX, 0.0);
        let mut div = 0u32;
        while div <= u8::MAX as u32 {
            div += 1;
            let fref = oschf / div as f64;
            let baud = 65536.0 * (1.0 - 16.0 * fbaud / fref);
            if baud < 0.0 {
                break; // strictly decreasing, no more valid values
            }
            let error = baud - ((baud + 0.5) as u16) as f64;
            if error < best.0 {
                best = (error, div, baud);
            }
        }

        let (_, best_div, best_baud) = best;
        assert!(best_div <= u8::MAX as u32);

        assert!(best_div == 1);
        assert!((best_baud + 0.5) as u16 == 35337);

        (best_div as u8, (best_baud + 0.5) as u16)
    };

    gclk.set_generator_config(
        2,
        GclkGeneratorConfig {
            division_factor: div as u16,
            run_in_standby: false,
            divsel: false,
            output_enable: false,
            output_off_value: false,
            enable: true,
            clock_source: GclkClockSource::Oschf,
        },
    );
    gclk.set_peripheral_channel_config(
        GclkPeripheral::EvsysSercom1Core,
        true,
        2,
    );

    let config = UsartConfig::uart(
        baud,
        DataOrder::LsbFirst,
        CharacterSize::Eight,
        StopBits::One,
        ParityCheck::None,
        ReceivePinout::Pad1,
        TransmitPinout::Pad0TxPad1Xck,
    );
    sercom.config_as_usart(config)
}
```

The we can rewrite our main function to write to read from the UART:

```rust
#[unsafe(no_mangle)]
extern "C" fn main() {
    // SAFETY: Peripherals::steal() is only called here.
    let mut peripherals = unsafe { Peripherals::steal() };

    critical_section(move |cs| {
        *SHARED_EIC.access(cs) = Some(peripherals.eic);
    });

    let sys_tick = &mut peripherals.sys_tick;
    let port = &mut peripherals.port;
    let mclk = &mut peripherals.mclk;
    let nvic = &mut peripherals.nvic;
    let gclk = &mut peripherals.gclk;

    config_sw0_interrupt(port, mclk, nvic);
    let uart = &mut config_uart(port, mclk, gclk, peripherals.sercom1);

    let mut buffer = [0; 16];
    let mut buffer_len = 0;

    let mut toggle: bool = false;
    loop {
        toggle = !toggle;
        set_led0(port, toggle);

        let msg = if toggle { "Led On\n" } else { "Led Off\n" };
        uart.transmit(msg.as_bytes());

        buffer_len += RTT.read(0, &mut buffer[buffer_len..]);
        while let Some(i) =
            buffer[..buffer_len].iter().position(|&x| x == b'\n')
        {
            match &buffer[..i] {
                b"panic" => panic!("oh no!"),
                b"hello" => println!("world!"),
                _ => {}
            }
            buffer.copy_within(i + 1..buffer_len, 0);
            buffer_len -= i + 1;
        }
        if buffer_len == buffer.len() {
            buffer_len = 0;
        }

        let flag = BUTTON_DOWN.load(Ordering::Relaxed);
        let ms = if flag { 100 } else { 1000 };

        // Main clock is at 4MHz
        sys_tick.init(ms * 4_000, true);
        let mut new_flag = flag;
        while !sys_tick.has_counted_to_zero() && flag == new_flag {
            wait_for_interrupt();
            new_flag = BUTTON_DOWN.load(Ordering::Relaxed);
        }

        // Stop the timer
        sys_tick.write_control(false, false);
    }
}
```

<TODO: VIDEO>

## DMA

One problem with our UART implementation is that we need to keep polling the SERCOM peripheral byte by byte. That is necessary because the SERCOM peripheral only have buffers with space for two received characters[^two-buffers].

[^two-bufferes]: If I understood the datasheet correctly, there is a shift registers, that accumulate the bits one by one, a buffer within the SERCOM clock domain, and another buffer in the APB bus clock domain.

For our configuration of 115200 Hz, 10 bits per frame, that means we need to pull the SERCOM peripheral every ~86 μs, or every 347 CPU cycles (at 4MHz). If we spend any timer longer than that doing something else, we risk loosing a char, triggering a buffer overflow error.

One way to solve it is by enabling the "receive complete" interrupt, and polling the SERCOM peripheral from within the interrupt. But, still, if we block in critical section or in a higher priority interrupt for more than 86 μs, we loose a character.

Fortunately, there is a feature that allows solving this problem: Direct Memory Access (DMA). DMA allows a peripheral to access memory directly, which, in our case, would be for the SERCOM peripheral write each receive byte to directly to a buffer in RAM, which may as big as we need them to be. 

DMA can also be used for transmitting side, where SERCOM would read the bytes to transmit directly from RAM, instead of the CPU needing to feed it byte by byte.

In the PIC32CM PL10 microcontroller, we have a dedicated peripheral for doing DMA, called DMA Controller (DMAC). Do DMAC is very flexible, allowing copy data from anywhere in memory to anywhere else, like memory-to-memory, peripheral-to-memory, memory-to-peripheral and even peripheral-to-peripheral.

For it to work, you need to put somewhere in memory a *transfer descriptor* data structure, that hold the source and destination address, how big is each individual copy (each individual copy is called a *beat*), how the source or destination address increment after every beat, and what triggers the transfer.

The SERCOM peripheral, for example, has a DMA request signal for when the TX DATA register is empty, and for when there is some data on the RX DATA register. So we could a transmit by specifying a buffer holding the data we want to transfer as the source address, the DATA register as the destination address, the beat size as a byte, increment the source address by 1 every beat, and the TX DATA register empty signal as the trigger for a beat. That would be:

```rust
```

That allows to do UART transmission asynchronously! We just need to make sure the buffer holding the DMA lives for the entire duration of the DMA transfer.

We can do the same for data reception, just set DATA as the source address and our buffer as the destination. One thing we need to handle, though, is when the buffer fills up. What we can do is do a double buffer schema, where after the first buffer fills up we configure the DMA to transfer to a second buffer, while the CPU parses the first.

Another cool feature in the DMAC peripheral is that we can make another transfer automatically start after the first one completes. In the transfer descriptor structure, we can specify the address of a next transfer to start, creating a linked link.

So we make two transfer descriptors, one transferring to the first buffer and pointing to the second transfer descriptor, and a second pointing to the second buffer and pointing to the first descriptor.

When the a transfer fininsh, the CPU parses and free the buffer, then update the pending transfer to 
