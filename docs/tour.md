# A guided tour of Heniek

This tour follows Heniek from the moment the machine starts until something
appears on your screen. Read it next to the code: every step names the file
and the function to open. You don't need to know ARM assembly or operating
systems already; new words are explained when they first appear.

Each milestone adds a chapter. Heniek was first written in C; since PRD 0012 it is
written in Rust, with the same design, so the chapters name the Rust files. (The
last C version is in git history, if you'd like to compare the two.)

---

## Chapter 1 (M1): from power-on to "Hello"

### 1. Someone loads us into memory

Heniek doesn't start itself. On QEMU, the `-kernel` option reads our
`kernel.elf` file and copies it into the emulated RAM at address
`0x4008_0000`. That address is chosen in [`linker.ld`](../linker.ld)
(`KERNEL_BASE`, passed in by the Makefile). Then QEMU points the CPU at our
first instruction, `_start`, and lets it run.

At that moment almost nothing is ready: there's no stack for compiled code to
use, and global variables contain whatever happened to be in memory.

### 2. The first instructions: [`cpu/boot.rs`](../cpu/boot.rs)

`_start` is written in assembly because Rust can't run yet (it's assembly inside a Rust
file, in a `global_asm!` block). It does seven small things:

1. **Park the other cores.** Each core reads its number from `MPIDR_EL1`.
   Everyone except core 0 goes to sleep in a `wfi` loop. Heniek uses one core.
2. **Get to EL1.** ARM CPUs have privilege levels called *Exception Levels*.
   EL1 is where an operating-system kernel belongs. QEMU starts us there,
   but a Raspberry Pi starts us one level higher, at EL2 (the hypervisor
   level), so `boot.rs` configures EL1 and "returns" into it with `eret`. You
   can watch this happen: `make test` boots once with
   `-M virt,virtualization=on`, which starts at EL2, and Heniek prints
   `(started at EL2, dropped to EL1)`.
3. **Put the CPU into a known state** by writing `SCTLR_EL1`: MMU off, caches off.
4. **Set up the stack.** Compiled code keeps local variables and return addresses on a
   stack. We point `sp` at the top of a 16 KiB area the linker reserved.
5. **Zero `.bss`.** A `static` whose starting value is all zeros, like
   `Global::new(0)`, isn't stored in the image: the linker gathers them all in
   `.bss` and expects that memory to be zeroed. Nobody else will do it, so we do.
6. **Install the exception vectors** by writing their address to `VBAR_EL1`
   (see step 5 below).
7. **Call `kmain()`.** From here on, it's Rust.

### 3. `kmain()`: [`kernel/main.rs`](../kernel/main.rs)

`kmain()` remembers two facts (the level we booted at, and the timer value
at boot), then calls `board::init()` in
[`board/qemu_virt.rs`](../board/qemu_virt.rs). That starts the serial port.

### 4. Printing: UART → `kprint!`

The serial port is a *UART*, driven by [`drivers/uart.rs`](../drivers/uart.rs).
Its registers appear at fixed memory addresses ("memory-mapped I/O"): writing
a byte to the data register at `0x0900_0000` sends it to your terminal. The
driver waits until there's room, then writes; that's all.

On top of that, [`kernel/console.rs`](../kernel/console.rs) provides
`kprint!`, which uses Rust's own formatting engine (`core::fmt`, the same one
behind `println!` in ordinary Rust programs) and hands each character it
produces to the UART. That's how the banner appears:

```
Heniek 1a2b3c4 (EL1, timer 62500000 Hz)
```

The timer frequency comes from the `CNTFRQ_EL0` register: the system counter
ticks 62.5 million times per second on QEMU.

### 5. When something goes wrong: [`cpu/vectors.rs`](../cpu/vectors.rs)

If an instruction fails (it reads an address where nothing exists, or it's
a breakpoint), the CPU stops and jumps into the *vector table*. That's a
2 KiB block of code with 16 fixed slots, one for each kind of event. Heniek's
slots all do the same thing:

1. switch to a separate small *panic stack* (in case the normal stack is
   what's broken),
2. save all 31 registers into a `TrapFrame`,
3. call `exception_panic()` in [`cpu/exceptions.rs`](../cpu/exceptions.rs),
   which prints them and halts.

Try it yourself:

```sh
make run KERNEL_TEST=brk     # runs a breakpoint instruction (brk) on purpose
make run KERNEL_TEST=abort   # reads an address past the end of RAM
```

and read the dump: `EC` says *what* happened, `ELR_EL1` *where* (look the
address up with `llvm-addr2line -e build/qemu-virt-test-brk/kernel.elf <ELR>`),
and `FAR_EL1` *which address* a bad memory access tried to use.

### 6. Goodbye

M1 has nothing else to do, so `kmain()` asks the "firmware" to switch the
machine off. On QEMU that's a *PSCI* call (`hvc #0` with function number
`SYSTEM_OFF` in `x0`), which QEMU answers by exiting. The automated tests
check that it exits cleanly.

**What you've seen in M1:** how an ARM CPU starts, exception levels, the
stack and `.bss`, memory-mapped device registers, a vector table, and a
firmware call.

---

## Chapter 2 (M2): a shell to talk to

After the banner, `kmain()` no longer powers off. It starts the shell's `main()` in
[`user/shell.rs`](../user/shell.rs), which never returns:

```
> help
help             list commands
echo ARGS...     print the arguments
...
```

### 1. Reading a line is our job

On a normal computer, the terminal driver collects what you type and hands
the program a finished line. Heniek has no terminal driver, so the shell
receives **every key as a raw byte** and does it all itself, in `read_line()`:

| You press | The byte | What the shell does |
|-----------|----------|---------------------|
| a letter | `'a'` (0x61) | stores it and **echoes** it back, otherwise you'd see nothing |
| Backspace | `0x7f` (or `0x08`) | forgets the last character and prints `"\b \b"`: back, space, back |
| Enter | `'\r'` | ends the line |
| Ctrl-C | `0x03` | throws the line away |
| an arrow key | `ESC [ A` | three bytes; we read and ignore all of them |

### 2. From a line to a command

`split_into_words()` finds the words *in place*: each word is a slice (`&str`)
of the line itself, and nothing is copied. That gives a list of words, like C's
`argc`/`argv`. `find_command()` looks the first word up in the table at
the bottom of [`user/commands.rs`](../user/commands.rs), and the shell calls
that command's function.

### 3. Asking the kernel for help

The shell never touches the UART or reads CPU registers itself. It calls a
few functions in [`user/syscalls.rs`](../user/syscalls.rs):
`write`, `read`, `uptime`, `info` and `power`. In M2 they
were ordinary functions in the kernel. That seemed like an unnecessary
detour, but it was deliberate: in M3 the shell becomes a separate,
unprivileged program, and only these five calls had to change (chapter 3).

### 4. Some commands worth reading

- **`uptime`** reads the system counter (`CNTPCT_EL0`) and turns ticks into
  nanoseconds without overflowing 64 bits (see `uptime()` in `kernel/syscall.rs`).
- **`info`** decodes `MIDR_EL1`, the register that says which CPU this is.
- **`peek 0x40200000`** shows the first bytes of the shell itself. The
  first word is the first instruction of `_user_start` in `user/main.rs`. (In M2,
  `peek 0x40080000` showed the kernel's first instruction. Since M3 that's
  forbidden; see chapter 3.)

**Try it:** the top of `user/commands.rs` walks you through adding your own
command.

**What you've seen in M2:** polled input, echo and line editing, parsing
into `argc`/`argv`, a command table, reading system registers, and a narrow
interface between the shell and the kernel.

---

## Chapter 3 (M3): walls between the kernel and the shell

Until now, the shell could read or overwrite anything: kernel variables,
the stack, device registers. One bug in a command could quietly break the
whole system. In M3 we build walls. The banner now says:

```
Heniek ... (EL1, timer 62500000 Hz)
MMU on: kernel memory is protected from user programs.
Type 'help' for commands.
```

### 1. Two privilege levels: EL1 and EL0

The CPU runs code at an **Exception Level**. The kernel runs at **EL1**,
where everything is allowed. The shell now runs at **EL0**, where the CPU
itself refuses privileged instructions (like reading `SCTLR_EL1`) and where
the MMU decides which memory is reachable. There are exactly two ways across:

```
          EL0: the shell                       EL1: the kernel
  ┌──────────────────────────────┐      ┌──────────────────────────────┐
  │ write(b"hi")                 │      │                              │
  │   mov x8, #1 ; svc #0  ──────┼─────▶│ user_exception_entry         │
  │                              │      │   save registers (trap frame)│
  │                              │      │   syscall::dispatch()        │
  │   x0 = 2 (the result)  ◀─────┼──────┤   eret                       │
  └──────────────────────────────┘      └──────────────────────────────┘
```

`svc` ("supervisor call") goes up, and `eret` ("exception return") comes
back down. Read [`user/syscalls.rs`](../user/syscalls.rs) (the user side),
then [`cpu/usermode.rs`](../cpu/usermode.rs) (the kernel side).

### 2. Page tables: who may touch what

[`cpu/mmu.rs`](../cpu/mmu.rs) builds the page tables and turns on the MMU.
Every address still means the same thing (an *identity map*), but each
piece of memory now has rules attached:

| Memory | Kernel (EL1) | Shell (EL0) |
|--------|--------------|-------------|
| kernel code | read, execute | nothing |
| kernel data and stack | read, write | nothing |
| guard page below the stack | nothing | nothing |
| user block (2 MiB) | read, write (never execute) | read, write, execute |
| devices (UART) | read, write | nothing |

Two details worth noticing:
- The kernel may never *execute* user memory (the PXN bit). Otherwise a
  kernel bug could be tricked into running code the user program wrote.
- The kernel's code is read-only and its data is never executable ("W^X":
  write or execute, never both).

### 3. The shell becomes a separate program

The shell is now linked on its own ([`user/user.ld`](../user/user.ld)) to
run at the start of the user block. It can't call a kernel function even by
mistake: it's compiled on its own, and the kernel's code isn't part of it. The
Makefile turns it into raw bytes (`user.bin`), and
[`kernel/user_loader.rs`](../kernel/user_loader.rs) glues those bytes into the
kernel with `include_bytes!`. At boot, the same file wipes the user block,
copies the shell in, and starts it at EL0 with `enter_user()`.

### 4. Never trust a pointer from user space

When the shell calls `write`, the address of its text (in `x0`) is just a
number it chose. The kernel runs at EL1 and *could* read kernel memory through it,
so the MMU can't help here. That's why every user pointer goes through
[`kernel/uaccess.rs`](../kernel/uaccess.rs) first: `user_range_ok()` checks that
the whole range lies inside the user block, written carefully so that a huge
`length` can't wrap around past the end of the address space.

### 5. Try to break it

The new `fault` command breaks one rule at a time:

```
> fault kread
Reading kernel memory at 0x0000000040080000...

[user fault: EC=0x24 (data abort from a lower EL) FAR=40080000 ELR=40200974]
[the kernel is fine; restarting the shell]
Type 'help' for commands.
>
```

Try `kwrite`, `kexec`, `priv` and `dev` too, and `peek 0x40080000`, which
worked in M2 and now faults. Each time the kernel notices, prints one
line, and starts a fresh copy of the shell. If the kernel itself crosses a
line, that's still a full panic: build with `make KERNEL_TEST=stack` to
watch the kernel stack overflow into its guard page.

**What you've seen in M3:** exception levels as privilege levels, page
tables and permission bits, `svc` and `eret`, trap frames, loading a
program, and why a kernel must check every pointer it's given.

---

## Chapter 4 (M4): the same kernel on a Raspberry Pi 4

Everything so far ran on QEMU's `virt` machine, an imaginary computer
designed for emulation. The Raspberry Pi 4 has the same CPU core (a
Cortex-A72) but a different **memory map**, a different way to **reboot**,
and **firmware** that starts before us. The port shows how well the board
layer works: apart from one new driver, only files in `board/` and the
Makefile changed.

| | QEMU `virt` | Raspberry Pi 4 |
|---|---|---|
| Who loads Heniek | QEMU, from `kernel.elf` | the GPU firmware, from `kernel8.img` on the SD card |
| Kernel address | `0x4008_0000` | `0x8_0000` |
| UART | `0x0900_0000`, 24 MHz clock | `0xFE20_1000`, 48 MHz (set in `config.txt`) |
| Starts at | EL1 (EL2 with `virtualization=on`) | EL2, so `boot.rs` drops to EL1 |
| Power off / reboot | PSCI firmware calls | the watchdog timer |

### 1. Pins have jobs

On the Pi, the UART isn't connected to anything until we say so. Each GPIO
pin can do one of several jobs, and [`board/rpi4.rs`](../board/rpi4.rs) gives
GPIO 14 and 15 their "alternate function 0": UART transmit and receive.

### 2. Rebooting with a watchdog

[`drivers/watchdog.rs`](../drivers/watchdog.rs) starts a countdown of a few
microseconds and lets it run out. Every write carries a password (`0x5A` in
the top byte), so a stray write can't reboot the board by accident.

### 3. Real caches

QEMU doesn't model CPU caches, so code that forgets cache maintenance works
in QEMU and then fails on a real board. `sync_instruction_cache()` in
[`cpu/mmu.rs`](../cpu/mmu.rs), called after copying the shell into memory, is
exactly the kind of code that only real hardware tests.

**Try it:** `make run BOARD=rpi4` boots the Pi image in QEMU's emulated Pi
4. With a real board, see [`board/README.md`](../board/README.md).

**What you've seen in M4:** board layers, firmware and boot files, pin
multiplexing, and why emulators aren't the whole truth.

---

## Chapter 5 (M5): starting from UEFI firmware

On QEMU and the Raspberry Pi, something copies Heniek to its address and jumps to
it. A Parallels Desktop VM works like a modern PC instead: it starts **UEFI
firmware**, which looks for a program at `\EFI\BOOT\BOOTAA64.EFI` on a disk, runs
it, and stays in charge of the machine until that program says it's done. So M5
adds a small program for the firmware to run: the **EFI loader** in [`efi/`](../efi/).

```
UEFI firmware
  └─ runs BOOTAA64.EFI (efi/loader.rs)     MMU on, firmware in charge
       1. prints a message on the VM window
       2. checks the UART address in the ACPI tables
       3. reserves the kernel's memory (AllocatePages)
       4. copies the kernel there (it's carried inside the loader)
       5. ExitBootServices: the firmware steps aside
       6. caches and MMU off (efi/handoff.rs), jump
  └─ cpu/boot.rs                           exactly as on every other board
```

### 1. An EFI application is just a file with a header

UEFI runs programs in the PE/COFF format, the format of Windows `.exe` files: an
"MZ" signature, the machine type (`0xaa64`), the entry point, and where the code
and data are. The Rust compiler knows UEFI as a target of its own
(`aarch64-unknown-uefi`), so it writes that header itself, and everything after it
is ordinary code, built by the same compiler as the kernel. (The C version of
Heniek wrote the header by hand, field by field, as Linux does for its arm64 image.)

### 2. Russian dolls

`BOOTAA64.EFI` contains `kernel.bin` (via `include_bytes!`, in
[`efi/loader.rs`](../efi/loader.rs)), which contains `user.bin`, the
shell. The kernel didn't change at all for Parallels: only a board header and this
loader are new.

### 3. Turning the lights off carefully

The firmware runs with the MMU and caches on, and the kernel expects them off. The
catch: the kernel copy may still be sitting in the data cache, not in memory. If we
just switched the caches off, the kernel would run whatever stale bytes were in
memory. [`efi/handoff.rs`](../efi/handoff.rs) cleans the caches first, then switches
them off, then throws away anything the CPU fetched in between.

### 4. Fail loudly, even before the kernel runs

Parallels doesn't document its virtual hardware, and it has changed between
releases. So before handing over, the loader compares the UART address in the
firmware's ACPI **DBG2** table with `board/parallels.rs`. If they differ, it says so
on the VM's screen instead of booting a kernel that would print nothing.

**Try it:** `make test` boots the loader under QEMU with open-source UEFI firmware
(edk2). On a Mac with Parallels, see [`docs/parallels.md`](parallels.md).

**What you've seen in M5:** UEFI firmware, PE/COFF files, boot services and
ExitBootServices, ACPI tables, and cache maintenance when switching the MMU off.

---

## Chapter 6 (M6, part 1): what's on a boot disk

`make image BOARD=rpi4` builds `heniek.img`, a whole USB stick in one file. Writing it
to a stick copies it byte for byte, so the stick ends up exactly like the file. What's in
those 64 MiB? Open [`tools/make_disk_image.py`](../tools/make_disk_image.py) alongside.

```
byte 0         MBR: "the disk has one partition, from sector 2048, type FAT32, bootable"
1 MiB          FAT32 boot sector: "512-byte sectors, 2 FATs of 1000 sectors, root in cluster 2"
               FSInfo, backup boot sector
               FAT #1, FAT #2: one 4-byte entry per cluster, "the next cluster of this file"
               clusters: the root directory, overlays/, then each file's bytes
64 MiB         (end)
```

### 1. The partition table

The first sector of a disk is the **Master Boot Record**. On a PC it once held boot
code. We only need its partition table: four 16-byte slots, saying where each partition
starts, how long it is, and its type (`0x0C`: FAT32). Every OS reads it, and so does the
Pi's bootloader.

### 2. FAT: a file system you can write by hand

FAT cuts the partition into **clusters** (here, one 512-byte sector each) and keeps a
table, the **File Allocation Table**, with one number per cluster: "this file continues in
cluster N", or "this is the end". A **directory** is just a file made of 32-byte entries:
name, attributes, size, and first cluster. To read `kernel8.img`, the firmware finds its
entry in the root directory, then follows the chain through the table.

Names longer than 8.3 (`bcm2711-rpi-4-b.dtb`) are stored in extra "long name" entries
just before the classic one, with a checksum tying them together. That's how Windows 95
added long names without breaking older systems.

### 3. Who finds whom

```
boot ROM (in the chip)       → reads the bootloader from the EEPROM on the board
EEPROM bootloader            → reads the MBR, finds the FAT partition, loads start4.elf
GPU firmware (start4.elf)    → reads config.txt, loads kernel8.img to 0x80000
cpu/boot.rs                  → Heniek, as in chapter 4
```

Each stage knows only how to find the next one. That chain is what "booting" means on
every computer, from a Pi to a PC with UEFI (chapter 5).

**Try it:** `make image-check BOARD=rpi4` checks the image with Linux's own tools
(`sfdisk`, `fsck.vfat`, `mtools`), then boots the kernel copied back out of it.
To write a stick, see [`docs/usb.md`](usb.md).

## Chapter 7 (M6, part 2): text on a screen

Until now every character went to the serial port. From M6 on, the same characters
also appear on a screen: the Pi's HDMI monitor, or the Parallels window. Open
[`drivers/screen.rs`](../drivers/screen.rs) alongside.

### 1. A framebuffer is just memory

A **framebuffer** is a block of memory with one 32-bit word per pixel, line after line.
Something else (the Pi's GPU, or the VM's graphics card) reads it 60 times a second and
sends it to the display. To make a pixel white, write `0x00ffffff` to its word: that's
all "graphics" is at this level.

```
pixel (x, y) is the word at   pixels + y * pixels_per_line + x
```

`pixels_per_line` can be bigger than the visible width: lines may be padded.

### 2. Where the framebuffer comes from

There's no standard place: each machine has its own way, and
[`drivers/framebuffer.rs`](../drivers/framebuffer.rs) has both of ours.

- **On the Pi**, the GPU owns the display, so we *ask* it, through the **mailbox**
  ([`drivers/mailbox.rs`](../drivers/mailbox.rs)): we write a message in RAM ("1920×1080,
  32 bits per pixel, please allocate a buffer, and how long is a line?"), post its
  address, and wait for the GPU to write its answers into the same message. Because the
  GPU reads RAM directly while our CPU works through its caches, the message's cache lines
  are cleaned before sending and invalidated before reading the answer.
- **Under UEFI** (Parallels, or QEMU with edk2), the firmware already set up a screen,
  and its **Graphics Output Protocol** (GOP) says where it is. But the firmware is gone
  once the kernel runs, so the EFI loader asks, and writes the answer into a small
  **boot info** record just below the kernel ([`efi/boot_info.rs`](../efi/boot_info.rs)).
  It passes the record's address in `x0`; `cpu/boot.rs` keeps it, and
  [`kernel/boot_info.rs`](../kernel/boot_info.rs) checks it before believing it.

### 3. Drawing text

A **font** is a picture per character. Ours ([`lib/font.rs`](../lib/font.rs), Spleen) is
8×16 pixels, one byte per row:

```
0x7c  .#####..
0xc6  ##...##.        to draw 'A' at column x, row y of the text grid:
0xfe  #######.        for each of its 16 rows, for each of the 8 bits:
0xc6  ##...##.          write the text colour where the bit is 1, black where it's 0
```

The screen keeps a **grid** of the characters it shows. To scroll, it moves the grid up
one row and redraws everything from it. It never reads the framebuffer, which is mapped
**uncached** ([`cpu/mmu.rs`](../cpu/mmu.rs), a third memory type in MAIR): every write goes
straight to memory, where the GPU can see it.

### 4. Testing what you can't see

CI has no monitor, so the tests take **screenshots**. `? REGEX` steps in a case file ask
QEMU for one (`screendump`), and [`tools/screen_text.py`](../tools/screen_text.py) turns
it back into text by matching each 8×16 cell against the same font: no guessing, an exact
match or nothing.

**Try it:** `make run-screen BOARD=rpi4` opens a QEMU window with the Pi's screen, and
`make run-screen` does the same for QEMU virt through UEFI. Type in the terminal and
watch the window. [`docs/parallels.md`](parallels.md) shows the real thing in a Parallels
window.

## Chapter 8 (M6, part 3): a key press, from the bottom up

A USB keyboard doesn't send characters to anyone. It waits to be asked. Between it and
our shell there are four layers, each a driver with one job
([`drivers/README.md`](../drivers/README.md) lists them in reading order):

```
hid.rs    "key 0x0b went down"       → 'h'
usb.rs    "who are you?" (descriptors), "send me your reports"
xhci.rs   rings of 16-byte requests in memory, shared with the controller
pci.rs    where the controller is, and switching it on
```

### 1. PCI Express: finding the controller

Every PCI device has a small **configuration space**: who made it, what kind of device
it is (a class code: `0x0c0330` is a USB 3 controller), and where its registers should
appear in memory (**BAR0**, a "base address register"). With **ECAM** that space is plain
memory, one 4 KiB page per device, so [`drivers/pci.rs`](../drivers/pci.rs) just reads
pages until it finds the right class. UEFI firmware has already given the BAR an address;
without firmware, we pick one ourselves.

On the Pi 4 nobody has even switched PCIe on. [`board/rpi4_pcie.rs`](../board/rpi4_pcie.rs)
does it: reset the link, tell the controller how addresses translate in both directions
(the CPU's `0x6_0000_0000` is PCIe's `0xC000_0000`, and PCIe's view of RAM is RAM's own),
wait for the link to come up, and ask the GPU firmware to load the USB chip's own firmware.
There's no ECAM there either: one 4 KiB window shows whichever device an index register
picks.

### 2. xHCI: talking through rings

The controller does USB's hard, fast work on its own. We talk to it mostly through
**memory**: we write requests ("TRBs", 16 bytes each) into a **ring** and ring a
**doorbell** register; it writes its answers into an **event ring**. Who owns each TRB
is told by one bit, the **cycle bit**, which flips each time a ring wraps around. That
way neither side ever has to say "I've read this" for every entry.

The controller reads and writes that memory itself (**DMA**), behind the CPU's back. So
it lives in its own uncached pages ([`linker.ld`](../linker.ld)'s `.dma` section), where
the CPU and the controller always see the same bytes.

### 3. USB: a device introduces itself

When something is plugged in, the controller reports a **port** change. Then
[`drivers/usb.rs`](../drivers/usb.rs) **enumerates** the device: reset the port, get a
**slot** (the controller's record of it), give it an address, and ask for its
**descriptors**, small records saying what it is and what it can do. A keyboard says
"I'm a HID device (class 3), and I speak the simple **boot protocol**". We then ask its
**interrupt endpoint** for a report, again and again.

Descriptors come from the device, so nothing in them is trusted: every length is checked
against the buffer (`make test` runs a kernel that breaks one on purpose).

A **hub** (class 9) is a device with ports of its own. We switch its ports on, and its
interrupt endpoint reports a bitmap of the ports where something changed. For each one we
ask the hub about that port, reset it *through the hub*, and enumerate what's there like
any other device. The controller finds a device behind hubs by its **route string**: the
hub port at each step down, 4 bits each. Heniek writes it the way Linux does:
`usb: keyboard on port 5.1.3` is on port 3 of the hub on port 1 of the hub on the
controller's port 5. On the Pi every USB-A socket is behind a hub, so this matters
there (`tests/usb_hub.txt` nests QEMU's hubs three deep).

### 4. HID: from reports to characters

A boot keyboard's report is 8 bytes: which modifier keys are down, then up to six keys
being held, as **usage numbers** (`0x04` is A, `0x28` Enter). They name keys, not
letters: the US layout table in [`drivers/hid.rs`](../drivers/hid.rs) turns them into
characters. A key was *just pressed* if it's in this report but wasn't in the last one.

Mice report how far they moved; tablets (Parallels' and QEMU's pointer) report where the
pointer *is*, as numbers from 0 to a maximum that their **report descriptor** tells us.
[`drivers/screen.rs`](../drivers/screen.rs) draws a pointing hand there.

### 5. Polling

Heniek's drivers don't use interrupts. While the shell waits for a key,
[`kernel/console.rs`](../kernel/console.rs) asks the serial port, then the USB controller.
Nothing gets lost in between: the controller queues its events in memory until we look.
Until M7 it asked over and over, millions of times a second; chapter 9 makes it sleep in
between.

**Try it:** `make run-screen` opens QEMU with a USB keyboard and tablet: click into the
window and type there. Run `mouse` and move the pointer. The tests drive QEMU's virtual
keyboard and mouse with `!` steps (`tests/usb.txt`).

## Chapter 9 (M7): sleeping, and Ctrl+C

At the prompt, Heniek has nothing to do. Before M7 it did nothing *very fast*: asking
"key yet?" nonstop kept a whole CPU core at 100%. A Mac's fans noticed, and a Pi got
warm. [PRD 0011](../prd/0011-idle-cpu.md) has the whole story; here's the shape of it.

### 1. `wfi`, and what wakes it

`wfi` ("wait for interrupt") stops the core until an interrupt arrives: in a VM the host
gets its CPU back; on a Pi the core uses less power. Something must wake it, and a person
can't type faster than once a millisecond, so we use an alarm clock: the CPU's own
**generic timer** ([`drivers/timer.rs`](../drivers/timer.rs)). "Raise your interrupt in
1 ms", `wfi`, look for keys, repeat ([`kernel/idle.rs`](../kernel/idle.rs)).

Neat detail: the kernel keeps interrupts **masked**. A masked interrupt still wakes
`wfi`; it just doesn't jump to a handler. So no handler is needed for this part.

### 2. The interrupt controller

The timer's signal doesn't go straight to the core: it goes through the **GIC**, which
decides what reaches which core ([`drivers/gic.rs`](../drivers/gic.rs)). We switch on
exactly one interrupt, number 27, the timer's. There are two generations to handle:

- **GICv2** (QEMU `virt`, the Pi's GIC-400): two blocks of registers in memory, the
  *distributor* and the *CPU interface*.
- **GICv3** (Parallels): each core's private interrupts live in its own
  *redistributor*, which must be woken up first, and the CPU interface became system
  registers (`ICC_...`).

Where is it? On QEMU and the Pi, the board header knows. Parallels publishes only ACPI
tables, so the EFI loader reads the **MADT** ([`efi/loader.rs`](../efi/loader.rs),
`find_gic()`) and passes the addresses on in the boot info record. Before trusting any
of it, `gic::init()` sets the timer to "now" and checks the interrupt really shows up
(`ISR_EL1`); otherwise `wfi` could sleep forever, so Heniek keeps polling instead.

One surprise: on QEMU's Pi, the three *other* cores still burned 300%. They wait in the
firmware's loop on `wfe`, which QEMU emulates as "keep going". [`board/rpi4.rs`](../board/rpi4.rs)
now sends them to `park_core`, where they sleep with `wfi` for good.

### 3. Ctrl+C: the first real interrupt handler

What if a program loops forever? Try `spin`. While a user program runs, its saved state
(`SPSR`) leaves interrupts **unmasked**, and the timer ticks every 1 ms. Each tick jumps
through the vector table's "lower EL, IRQ" slot to `user_interrupt_entry`
([`cpu/usermode.rs`](../cpu/usermode.rs)): save every register, ask the GIC "which
interrupt?" (`IAR`), tell it "done" (`EOIR`), look for Ctrl+C, set the next tick, and put
every register back as it was. The program never notices, unless you pressed Ctrl+C:
then it ends with `[stopped by Ctrl+C]` and the shell starts again. Other keys typed
meanwhile wait in a small queue for it.

The kernel itself is never interrupted: entering the kernel masks interrupts, and it never
unmasks them. So none of the kernel's code has to worry about being cut off halfway.

**Try it:** `make run`, then `info` (look for `Idle`), then `spin` and Ctrl+C. The tests
measure QEMU's own CPU time with a `% CPU < 25` step (`tests/idle.txt`).
