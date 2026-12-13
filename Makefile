# Makefile — build, run and test Heniek
#
# Everyday commands:
#   make            build the kernel for the default board (qemu-virt)
#   make run        build and boot it in QEMU (quit QEMU with Ctrl-A, then x)
#   make run-screen the same, with a window showing Heniek's screen (PRD 0009)
#   make test       boot it headless and run the automated tests
#   make gdb        boot paused, waiting for a debugger
#   make size       check the image against the size budget (PRD 0000)
#   make loc        count lines of code against the line budget
#   make lint       check the educational conventions (PRD 0006)
#   make image BOARD=rpi4    a disk image for a Pi 4's USB stick or SD card (docs/usb.md)
#   make usb DISK=/dev/disk4 write that image to a USB stick, with safety checks
#   make sdcard BOARD=rpi4   the same boot files as a folder, to copy by hand
#   make parallels  boot Heniek in a Parallels Desktop VM (docs/parallels.md)
#   make clean      delete everything that was built
#
# Settings you can change on the command line, e.g. `make run BOARD=rpi4`:
#   BOARD=qemu-virt|rpi4|parallels  which machine to build for
#   TOOLCHAIN=llvm|gnu        clang + ld.lld (default) or GCC + GNU ld
#   CROSS=aarch64-linux-gnu-  prefix of the GNU tools (TOOLCHAIN=gnu only)
#   KERNEL_TEST=brk|abort|stack  build a test kernel that crashes on purpose
#                                (also noscreen, baddesc, lostreport, hidparse: see the test target)
#                             (noscreen, Pi only: the GPU refuses a screen)
#   TEST_SYSCALLS=1           add the hidden `sctest` command to the shell
#   LOADER_DEBUG=1            the EFI loader runs efi/probe.c first: it reports the
#                             ACPI tables, screen modes, PCI and USB devices
#   USB_DEBUG=1               the kernel prints what USB devices say: descriptors,
#                             port changes and every report (make parallels USB_DEBUG=1)
#   IDLE_DEBUG=1              every 2 s the kernel prints how it slept: wake-ups, time
#                             asleep and awake for each, USB events (PRD 0011)
#
# Everything is built into build/<board>/, never next to the sources.

# ---------------------------------------------------------------------------
# Settings
# ---------------------------------------------------------------------------

BOARD     ?= qemu-virt
TOOLCHAIN ?= llvm

# The milestone we are working on decides the size budgets (PRD 0000).
MILESTONE := M7

# The version string printed in the banner: the current git commit (BLD-4).
VERSION := $(shell git describe --always --dirty 2>/dev/null || echo unknown)

# ---------------------------------------------------------------------------
# Budgets (PRD 0000, "Size budgets"): image bytes and code lines.
# ---------------------------------------------------------------------------

ifeq ($(MILESTONE),M1)
  SIZE_BUDGET := 8192
  LINE_BUDGET := 1000
else ifeq ($(MILESTONE),M2)
  SIZE_BUDGET := 16384
  LINE_BUDGET := 1500
else ifneq ($(filter M3 M4,$(MILESTONE)),)
  SIZE_BUDGET := 24576
  LINE_BUDGET := 2000
else ifeq ($(MILESTONE),M5)
  SIZE_BUDGET := 24576
  LINE_BUDGET := 2400
else ifeq ($(MILESTONE),M6)
  SIZE_BUDGET := 65536
  LINE_BUDGET := 5500
else
  # M7 (PRD 0011 D6): room for the idle CPU and 0010 part B (the Pi's PCIe, hubs).
  SIZE_BUDGET := 65536
  LINE_BUDGET := 6500
endif
# The EFI loader (PRD 0007), not counting the kernel it carries.
# The EFI loader, without the kernel inside it: 4 KiB in M5, 6 KiB from M6
# on, for the Parallels screen and USB support (PRD 0008 D8).
LOADER_BUDGET := $(if $(filter M5,$(MILESTONE)),4096,6144)

# ---------------------------------------------------------------------------
# Toolchain: which compiler, linker and helpers to use (BLD-1)
# ---------------------------------------------------------------------------

ifeq ($(TOOLCHAIN),llvm)
  # clang can compile for any target; --target says "64-bit ARM, no OS".
  CC      := clang --target=aarch64-none-elf
  LD      := ld.lld
  OBJCOPY := llvm-objcopy
  SIZE    := llvm-size
  READELF := llvm-readelf
else ifeq ($(TOOLCHAIN),gnu)
  # GCC needs a separate cross compiler per target; CROSS is its name prefix.
  # On an ARM64 Linux machine the native tools work too: make TOOLCHAIN=gnu CROSS=
  CROSS   ?= aarch64-none-elf-
  CC      := $(CROSS)gcc
  LD      := $(CROSS)ld
  OBJCOPY := $(CROSS)objcopy
  SIZE    := $(CROSS)size
  READELF := $(CROSS)readelf
else
  $(error TOOLCHAIN must be llvm or gnu)
endif

# ---------------------------------------------------------------------------
# Board settings: load address, extra source files, how QEMU emulates it
# ---------------------------------------------------------------------------

# KERNEL_BASE: where the kernel is loaded. USER_BASE: the 2 MiB block the
# shell runs in (M3). Both must agree with board/<name>.h's memory map.
# BIN_NAME: the flat binary's file name. IMAGE_NAME: the file QEMU boots.
ifeq ($(BOARD),qemu-virt)
  KERNEL_BASE  := 0x40080000
  USER_BASE    := 0x40200000
  BOARD_SRCS   := board/psci.c
  BIN_NAME     := kernel.bin
  IMAGE_NAME   := kernel.elf
  QEMU_MACHINE := -M virt -cpu cortex-a72 -smp 1 -m 128M
else ifeq ($(BOARD),rpi4)
  # The Pi's firmware loads "kernel8.img" (a flat binary) at 0x80000 (RPI-1).
  KERNEL_BASE  := 0x80000
  USER_BASE    := 0x200000
  BOARD_SRCS   := drivers/watchdog.c drivers/mailbox.c board/rpi4-pcie.c
  BIN_NAME     := kernel8.img
  IMAGE_NAME   := kernel8.img
  QEMU_MACHINE := -M raspi4b
else ifeq ($(BOARD),parallels)
  # Started by UEFI through the EFI loader (efi/), which copies the kernel to
  # KERNEL_BASE. RAM starts at 1 GiB as on QEMU virt, so the addresses match.
  KERNEL_BASE  := 0x40080000
  USER_BASE    := 0x40200000
  BOARD_SRCS   := board/psci.c
  BIN_NAME     := kernel.bin
  IMAGE_NAME   := heniek.iso
  NO_QEMU      := QEMU can't emulate a Parallels VM: use make parallels (docs/parallels.md)
else
  $(error Unknown BOARD '$(BOARD)'. Known boards: qemu-virt rpi4 parallels)
endif

# ---------------------------------------------------------------------------
# Compiler and linker flags (PRD 0001, technical notes)
# ---------------------------------------------------------------------------

CFLAGS := -std=gnu11 -Os -g -Wall -Wextra -Werror
# Freestanding: no operating system and no C library underneath us.
CFLAGS += -ffreestanding -fno-builtin -nostdlib -fno-common
# Generate plain code at a fixed address: no position-independent code, no
# stack-protector checks (they need runtime support we don't have).
CFLAGS += -fno-pic -fno-pie -mcmodel=small -fno-stack-protector
# Never use the floating-point/SIMD registers (we don't enable them), and
# never make unaligned memory accesses (they fault while the MMU is off).
CFLAGS += -mgeneral-regs-only -mstrict-align -mno-outline-atomics
# Leave out unwinding tables, and put each function in its own section so
# the linker can drop unused ones: both keep the image small.
CFLAGS += -fno-asynchronous-unwind-tables -fno-unwind-tables -ffunction-sections -fdata-sections
# Find headers relative to the repository root: #include "cpu/cpu.h".
CFLAGS += -I.
CFLAGS += -DBOARD_HEADER='"board/$(BOARD).h"' -DHENIEK_VERSION='"$(VERSION)"'
ifeq ($(TOOLCHAIN),gnu)
  # Stop GCC from turning our memset() loop into a call to memset() itself.
  CFLAGS += -fno-tree-loop-distribute-patterns
endif
ifneq ($(KERNEL_TEST),)
  # KERNEL_TEST=brk becomes the C macro KERNEL_TEST_BRK (see kernel/main.c).
  CFLAGS += -DKERNEL_TEST_$(shell echo $(KERNEL_TEST) | tr a-z A-Z)
endif
ifneq ($(TEST_SYSCALLS),)
  CFLAGS += -DTEST_SYSCALLS
endif
ifneq ($(USB_DEBUG),)
  CFLAGS += -DUSB_DEBUG
endif
ifneq ($(IDLE_DEBUG),)
  CFLAGS += -DIDLE_DEBUG
endif

# Linker flags shared by the kernel and the shell.
LDFLAGS_COMMON := -nostdlib --gc-sections -z max-page-size=4096
ifeq ($(TOOLCHAIN),gnu)
  # The shell's single memory block is readable, writable and executable on
  # purpose (PRD 0005); tell GNU ld not to warn about it.
  LDFLAGS_USER_EXTRA := --no-warn-rwx-segments
endif
KERNEL_LDFLAGS := $(LDFLAGS_COMMON) -T linker.ld \
                  --defsym=KERNEL_BASE=$(KERNEL_BASE) --defsym=USER_BASE=$(USER_BASE)
USER_LDFLAGS   := $(LDFLAGS_COMMON) -T user/user.ld --defsym=USER_BASE=$(USER_BASE) \
                  $(LDFLAGS_USER_EXTRA)

# ---------------------------------------------------------------------------
# Source files, listed by hand so you can see the whole kernel at a glance
# ---------------------------------------------------------------------------

# The kernel (runs at EL1).
KERNEL_SRCS := \
	cpu/boot.S \
	cpu/vectors.S \
	cpu/exceptions.c \
	cpu/mmu.c \
	cpu/usermode.S \
	board/$(BOARD).c \
	drivers/uart.c \
	drivers/framebuffer.c \
	drivers/screen.c \
	drivers/pci.c \
	drivers/xhci.c \
	drivers/usb.c \
	drivers/hid.c \
	drivers/gic.c \
	kernel/main.c \
	kernel/boot_info.c \
	kernel/console.c \
	kernel/idle.c \
	kernel/panic.c \
	kernel/syscall.c \
	kernel/uaccess.c \
	kernel/user_loader.c \
	kernel/user_image.S \
	lib/printf.c \
	lib/string.c \
	lib/font.c \
	$(BOARD_SRCS)
# The report descriptor parser's test (tests/hidparse.c) is test-only code.
ifeq ($(KERNEL_TEST),hidparse)
  KERNEL_SRCS += tests/hidparse.c
endif

# The shell: a separate program (runs at EL0). lib/ is compiled for both.
USER_SRCS := \
	user/start.S \
	user/syscalls.S \
	user/shell.c \
	user/commands.c \
	user/print.c \
	lib/printf.c \
	lib/string.c

# Each board, toolchain and test variant gets its own build directory, so
# they never mix: build/qemu-virt, build/qemu-virt-gnu, build/qemu-virt-test-brk, ...
BASE_BUILD := build/$(BOARD)$(if $(filter gnu,$(TOOLCHAIN)),-gnu)
BUILD      := $(BASE_BUILD)$(if $(KERNEL_TEST),-test-$(KERNEL_TEST))$(if $(TEST_SYSCALLS),-test-syscalls)
ELF      := $(BUILD)/kernel.elf
BIN      := $(BUILD)/$(BIN_NAME)
QEMU_IMAGE := $(BUILD)/$(IMAGE_NAME)
USER_ELF := $(BUILD)/user.elf
USER_BIN := $(BUILD)/user.bin

# The EFI loader (PRD 0007): a UEFI program that carries the kernel. Built
# for boards started by UEFI (parallels), and for qemu-virt to test it.
EFI_SRCS := \
	efi/header.S \
	efi/loader.c \
	efi/handoff.S \
	lib/printf.c \
	lib/string.c \
	$(if $(LOADER_DEBUG),efi/probe.c)
EFI_ELF  := $(BUILD)/efi-loader.elf
EFI_APP  := $(BUILD)/BOOTAA64.EFI
ESP_IMG  := $(BUILD)/esp.img
BOOT_ISO := $(BUILD)/heniek.iso

# Object files: build/qemu-virt/kernel-side/cpu/boot.o for cpu/boot.S, and
# build/qemu-virt/user-side/lib/printf.o for the shell's copy of lib/printf.c.
KERNEL_OBJS := $(patsubst %,$(BUILD)/kernel-side/%.o,$(basename $(KERNEL_SRCS)))
USER_OBJS   := $(patsubst %,$(BUILD)/user-side/%.o,$(basename $(USER_SRCS)))
EFI_OBJS    := $(patsubst %,$(BUILD)/efi-side/%.o,$(basename $(EFI_SRCS)))

# ---------------------------------------------------------------------------
# Build rules
# ---------------------------------------------------------------------------

.PHONY: all run run-screen gdb test size loc lint clean sdcard boot-files image image-check usb efi parallels parallels-setup

all: $(ELF) $(BIN) $(if $(filter parallels,$(BOARD)),$(BOOT_ISO))

# Compile one C file. -MMD writes a .d file listing the headers it used, so
# changing a header rebuilds everything that includes it. Kernel and shell
# use the same flags; only the output directory differs.
# USB_DEBUG and IDLE_DEBUG build into the same folder (so `make parallels
# USB_DEBUG=1` boots it), so like LOADER_DEBUG below, its value is kept in a file that the
# kernel's files depend on: switching it rebuilds them.
KERNEL_SETTINGS := $(BUILD)/kernel-side/settings.txt
ifeq ($(filter clean,$(MAKECMDGOALS)),)
  KERNEL_SETTING_TEXT := USB_DEBUG=$(USB_DEBUG) IDLE_DEBUG=$(IDLE_DEBUG)
  $(shell mkdir -p $(BUILD)/kernel-side && echo '$(KERNEL_SETTING_TEXT)' | \
          cmp -s - $(KERNEL_SETTINGS) || echo '$(KERNEL_SETTING_TEXT)' > $(KERNEL_SETTINGS))
endif

$(BUILD)/kernel-side/%.o: %.c Makefile $(KERNEL_SETTINGS)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

$(BUILD)/user-side/%.o: %.c Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

# Assemble one .S file (capital S: it goes through the C preprocessor first).
$(BUILD)/kernel-side/%.o: %.S Makefile $(KERNEL_SETTINGS)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

$(BUILD)/user-side/%.o: %.S Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

# The EFI loader's files also need the kernel's and the shell's addresses.
#
# UEFI loads the loader at whatever address it likes, and the loader has no
# relocation table, so its code must never contain an absolute address: it
# reaches everything PC-relatively. Compilers like to turn a switch into a
# table of addresses (a "jump table" or "lookup table"); these flags forbid
# that, and the check after linking ($(EFI_ELF)) catches anything else.
EFI_CFLAGS := $(CFLAGS) -DKERNEL_BASE_ADDRESS=$(KERNEL_BASE)UL -DUSER_BASE_ADDRESS=$(USER_BASE)UL \
              $(if $(LOADER_DEBUG),-DLOADER_DEBUG) -fno-jump-tables \
              $(if $(filter gnu,$(TOOLCHAIN)),-fno-tree-switch-conversion)

# LOADER_DEBUG changes what the loader contains, but it's a command-line
# setting, not a file, so make can't see it change. This little file holds
# its current value and is rewritten only when the value changes: the
# loader's files depend on it, so switching LOADER_DEBUG rebuilds them.
EFI_SETTINGS := $(BUILD)/efi-side/settings.txt
ifeq ($(filter clean,$(MAKECMDGOALS)),)
  $(shell mkdir -p $(BUILD)/efi-side && echo 'LOADER_DEBUG=$(LOADER_DEBUG)' | \
          cmp -s - $(EFI_SETTINGS) || echo 'LOADER_DEBUG=$(LOADER_DEBUG)' > $(EFI_SETTINGS))
endif

$(BUILD)/efi-side/%.o: %.c Makefile $(EFI_SETTINGS)
	@mkdir -p $(dir $@)
	$(CC) $(EFI_CFLAGS) -MMD -c $< -o $@

$(BUILD)/efi-side/%.o: %.S Makefile $(EFI_SETTINGS)
	@mkdir -p $(dir $@)
	$(CC) $(EFI_CFLAGS) -MMD -c $< -o $@

# Step 1: link the shell on its own. If it calls a kernel function, this
# fails with "undefined reference": user code can't reach the kernel (BLD-5).
$(USER_ELF): $(USER_OBJS) user/user.ld
	$(LD) $(USER_LDFLAGS) $(USER_OBJS) -o $@

# Step 2: the shell's raw bytes, ready to be embedded in the kernel.
$(USER_BIN): $(USER_ELF)
	$(OBJCOPY) -O binary $< $@

# Step 3: kernel/user_image.S embeds user.bin with .incbin, so it must be
# rebuilt whenever user.bin changes, and needs to know the file's path.
$(BUILD)/kernel-side/kernel/user_image.o: kernel/user_image.S $(USER_BIN)
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -DUSER_IMAGE_PATH='"$(USER_BIN)"' -MMD -c $< -o $@

# Step 4: link the kernel into an ELF file, the format QEMU and debuggers understand.
$(ELF): $(KERNEL_OBJS) linker.ld
	$(LD) $(KERNEL_LDFLAGS) $(KERNEL_OBJS) -o $@

# Step 5: strip the ELF down to the raw bytes that go into memory: the
# "flat binary". This is what a Raspberry Pi loads, and what the size
# budget measures.
$(BIN): $(ELF)
	$(OBJCOPY) -O binary $< $@

# ---- The EFI loader and boot images (PRD 0007) ----

# The loader embeds the flat kernel binary, as the kernel embeds the shell.
$(BUILD)/efi-side/efi/kernel_image.o: efi/kernel_image.S $(BIN)
	@mkdir -p $(dir $@)
	$(CC) $(EFI_CFLAGS) -DKERNEL_IMAGE_PATH='"$(BIN)"' -MMD -c $< -o $@

# After linking: refuse 64-bit absolute addresses outside debug information
# (see EFI_CFLAGS). The PE/COFF header's 32-bit fields (efi/header.S) are
# meant to be absolute, so only 64-bit ones count.
$(EFI_ELF): $(EFI_OBJS) $(BUILD)/efi-side/efi/kernel_image.o efi/efi.ld $(EFI_SETTINGS)
	$(LD) $(LDFLAGS_COMMON) $(LDFLAGS_USER_EXTRA) -T efi/efi.ld \
		$(EFI_OBJS) $(BUILD)/efi-side/efi/kernel_image.o -o $@
	@for object in $(EFI_OBJS); do \
		$(READELF) -rW $$object | awk -v object=$$object \
			'/^Relocation section/ { section = $$3 } \
			 /R_AARCH64_ABS64/ && section !~ /debug/ { print object ": absolute address in " section; bad = 1 } \
			 END { exit bad }' || { rm -f $@; \
			echo "ERROR: the EFI loader must not contain absolute addresses (see EFI_CFLAGS)."; exit 1; }; \
	done

# The PE/COFF header is already inside (efi/header.S): just strip the ELF.
$(EFI_APP): $(EFI_ELF)
	$(OBJCOPY) -O binary $< $@

# A FAT image and a bootable ISO with \EFI\BOOT\BOOTAA64.EFI on them.
$(BOOT_ISO): $(EFI_APP) tools/make_boot_image.py
	python3 tools/make_boot_image.py --efi $(EFI_APP) --fat $(ESP_IMG) --iso $(BOOT_ISO)

efi: $(BOOT_ISO)

-include $(KERNEL_OBJS:.o=.d) $(USER_OBJS:.o=.d) $(EFI_OBJS:.o=.d)

# ---------------------------------------------------------------------------
# Running and debugging
# ---------------------------------------------------------------------------

QEMU := qemu-system-aarch64
# -nic none: no network card (Heniek has no network driver, and QEMU's
#            default card needs extra firmware files).
# -no-reboot: when the guest resets, exit QEMU instead of booting again.
QEMU_COMMON := $(QEMU_MACHINE) -nic none -no-reboot

# Interactive: the serial console is your terminal. Ctrl-A then x quits.
run: all
	$(if $(NO_QEMU),$(error $(NO_QEMU)))
	$(QEMU) $(QEMU_COMMON) -nographic -kernel $(QEMU_IMAGE)

# With a window for the screen; the serial console stays in your terminal
# (mon:stdio: Ctrl-A then x quits, as with `make run`). On the Pi, QEMU
# emulates the GPU's framebuffer. On qemu-virt the screen only exists when
# started through UEFI, so this boots the EFI loader with a simple display
# device (ramfb), like `make test` does (PRD 0009 TST-24), plus a USB keyboard and a
# tablet: click into the window, and type there or point at it (PRD 0010).
run-screen: all
	$(if $(NO_QEMU),$(error $(NO_QEMU)))
ifeq ($(BOARD),qemu-virt)
	$(if $(EDK2_FIRMWARE),,$(error no UEFI firmware for QEMU found: install qemu-efi-aarch64 or set EDK2_FIRMWARE))
	$(MAKE) --no-print-directory efi
	$(subst -display none,,$(subst -serial stdio -monitor none,-serial mon:stdio,$(call EFI_QEMU,-M virt))) \
		-device ramfb -device qemu-xhci -device usb-kbd -device usb-tablet
else
	$(QEMU) $(QEMU_COMMON) -serial mon:stdio -kernel $(QEMU_IMAGE)
endif

# Start paused (-S) with a GDB server on port 1234 (-s).
gdb: all
	$(if $(NO_QEMU),$(error $(NO_QEMU)))
	@echo "In another terminal run:"
	@echo "  gdb-multiarch $(ELF) -ex 'target remote :1234' -ex 'break kmain' -ex continue"
	$(QEMU) $(QEMU_COMMON) -nographic -s -S -kernel $(QEMU_IMAGE)

# ---------------------------------------------------------------------------
# Tests (PRD 0003): each case file boots a fresh QEMU and checks the output.
# ---------------------------------------------------------------------------

# For tests the serial console is plain stdin/stdout (no Ctrl-A handling).
TEST_QEMU := $(QEMU) $(QEMU_COMMON) -display none -serial stdio -monitor none -kernel
RUN_TESTS := python3 tests/run.py

# Case files run on the normal kernel. The QEMU virt machine starts at EL1;
# the Pi (real or emulated) always starts at EL2.
ifeq ($(BOARD),qemu-virt)
  MAIN_CASES := tests/boot.txt tests/shell.txt tests/reboot.txt tests/isolation.txt \
	tests/usb_nocontroller.txt tests/idle.txt tests/stop.txt
else
  # shell.txt types QEMU-virt addresses (peek 0x40200000), so it's virt-only.
  MAIN_CASES := tests/boot_el2.txt tests/reboot.txt tests/isolation.txt tests/idle.txt tests/stop.txt
endif

# UEFI firmware for QEMU (edk2), to test the EFI loader (PRD 0007 TST-10):
# Debian/Ubuntu package qemu-efi-aarch64, or Homebrew's qemu on a Mac.
EDK2_FIRMWARE ?= $(firstword $(wildcard /usr/share/qemu-efi-aarch64/QEMU_EFI.fd \
	/opt/homebrew/share/qemu/edk2-aarch64-code.fd /usr/local/share/qemu/edk2-aarch64-code.fd))
# QEMU with UEFI firmware, booting our ISO from a virtual CD drive. Booting
# through the firmware takes longer, so these tests get more time per step.
EFI_QEMU = $(QEMU) $(1) -cpu cortex-a72 -smp 1 -m 256M -nic none -no-reboot -display none \
	-serial stdio -monitor none -bios $(EDK2_FIRMWARE) -device virtio-scsi-pci \
	-drive if=none,id=cd,format=raw,media=cdrom,readonly=on,file=$(BOOT_ISO) -device scsi-cd,drive=cd
EFI_TIMEOUTS := --step-timeout 60 --file-timeout 120

# USB (PRD 0010): QEMU's xHCI controller with these devices on it ($(1)), and
# the kernel image ($(2)). The `!` steps of the case files type on the
# keyboard and move the mouse through QEMU's monitor.
# Hubs three deep with a keyboard at the bottom, and a mouse on the first one
# (PRD 0010 TST-20). QEMU names hub ports "1.2": port 2 of the hub on port 1.
USB_HUBS = -device usb-hub,bus=xhci.0,port=1 -device usb-hub,bus=xhci.0,port=1.1 \
	-device usb-hub,bus=xhci.0,port=1.1.1 -device usb-kbd,bus=xhci.0,port=1.1.1.1 \
	-device usb-mouse,bus=xhci.0,port=1.2
USB_QEMU = $(QEMU) $(QEMU_COMMON) -display none -serial stdio -monitor none \
	-device qemu-xhci,id=xhci $(1) -kernel $(2)
# Through UEFI, like Parallels: a keyboard, a tablet (an absolute pointer) and
# a SuperSpeed USB stick (the boot ISO again, read-only).
EFI_USB_DEVICES = -device ramfb -device qemu-xhci -device usb-kbd -device usb-tablet \
	-drive if=none,id=stick,format=raw,readonly=on,file=$(BOOT_ISO) -device usb-storage,drive=stick

ifeq ($(BOARD),parallels)
# A Parallels VM can't be started by QEMU: talk to the real VM instead (HOST-5).
test: all
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "python3 tools/parallels.py run --stdio \
		--vm $(PARALLELS_VM) --socket $(PARALLELS_SOCKET)" tests/boot.txt tests/isolation.txt
else
test: all
	@# Host-side unit tests (Python): the checks that keep `make usb` safe.
	python3 -m unittest discover -s tests -p 'test_*.py'
	$(MAKE) --no-print-directory KERNEL_TEST=brk all
	$(MAKE) --no-print-directory KERNEL_TEST=abort all
	$(MAKE) --no-print-directory KERNEL_TEST=stack all
	$(MAKE) --no-print-directory TEST_SYSCALLS=1 all
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(QEMU_IMAGE)" $(MAIN_CASES)
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-brk/$(IMAGE_NAME)" tests/crash_brk.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-abort/$(IMAGE_NAME)" tests/crash_abort.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-stack/$(IMAGE_NAME)" tests/crash_stack.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-syscalls/$(IMAGE_NAME)" tests/syscalls.txt
ifeq ($(BOARD),rpi4)
	@# The HDMI screen, read back with screenshots (PRD 0009 TST-15, TST-16),
	@# a GPU that refuses to give us one (TST-17), and no PCIe (0010 TST-34).
	$(MAKE) --no-print-directory KERNEL_TEST=noscreen all
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(QEMU_IMAGE)" tests/screen.txt tests/rpi4_nopcie.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-noscreen/$(IMAGE_NAME)" tests/noscreen.txt
endif
ifeq ($(BOARD),qemu-virt)
	@# USB keyboards and mice (PRD 0010 TST-19, TST-21, TST-22, TST-23).
	$(MAKE) --no-print-directory KERNEL_TEST=baddesc all
	$(RUN_TESTS) --cmd "$(call USB_QEMU,-device usb-kbd -device usb-mouse,$(QEMU_IMAGE))" tests/usb.txt
	$(RUN_TESTS) --cmd "$(call USB_QEMU,,$(QEMU_IMAGE))" tests/usb_none.txt tests/usb_hotplug.txt
	$(RUN_TESTS) --cmd "$(call USB_QEMU,$(USB_HUBS),$(QEMU_IMAGE))" tests/usb_hub.txt
	$(RUN_TESTS) --cmd "$(call USB_QEMU,-device usb-kbd,$(BASE_BUILD)-test-baddesc/$(IMAGE_NAME))" \
		tests/usb_baddesc.txt
	$(MAKE) --no-print-directory KERNEL_TEST=hidparse all
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-hidparse/$(IMAGE_NAME)" tests/hidparse.txt
	$(MAKE) --no-print-directory KERNEL_TEST=lostreport all
	$(RUN_TESTS) --cmd "$(call USB_QEMU,-device usb-mouse,$(BASE_BUILD)-test-lostreport/$(IMAGE_NAME))" \
		tests/usb_lostreport.txt
	@# GICv3, the interrupt controller Parallels has (PRD 0011 TST-30).
	$(RUN_TESTS) --cmd "$(subst -M virt,-M virt$(,)gic-version=3,$(TEST_QEMU)) $(QEMU_IMAGE)" \
		tests/boot.txt tests/shell.txt tests/idle.txt tests/stop.txt
	$(RUN_TESTS) --cmd "$(subst -M virt,-M virt$(,)gic-version=3,$(call USB_QEMU,-device usb-kbd -device usb-mouse,$(QEMU_IMAGE)))" \
		tests/usb.txt
	@# The same kernel, started at EL2 like on a Raspberry Pi (TST-7).
	$(RUN_TESTS) --cmd "$(subst -M virt,-M virt$(,)virtualization=on,$(TEST_QEMU)) $(QEMU_IMAGE)" tests/boot_el2.txt
	@# The same kernel again, started by UEFI firmware through the EFI loader,
	@# with the firmware at EL1 and at EL2 (PRD 0007 TST-10).
ifneq ($(EDK2_FIRMWARE),)
	$(MAKE) --no-print-directory efi
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "$(call EFI_QEMU,-M virt)" tests/efi.txt
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "$(call EFI_QEMU,-M virt$(,)virtualization=on)" tests/boot_el2.txt
	@# With a plain framebuffer device, as in Parallels: the screen through
	@# GOP and the boot info record (PRD 0009 TST-24).
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "$(call EFI_QEMU,-M virt) -device ramfb" tests/efi_screen.txt
	@# USB through the firmware: hand-over, ECAM from ACPI, a tablet and a
	@# SuperSpeed device (PRD 0010 TST-25).
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "$(call EFI_QEMU,-M virt) $(EFI_USB_DEVICES)" tests/efi_usb.txt
	@# ... and again after a reboot (no -no-reboot: QEMU restarts the machine).
	$(RUN_TESTS) $(EFI_TIMEOUTS) --cmd "$(subst -no-reboot,,$(call EFI_QEMU,-M virt)) $(EFI_USB_DEVICES)" \
		tests/efi_usb_reboot.txt
else
	@echo "NOTE: no UEFI firmware for QEMU found, so the EFI loader tests were skipped."
	@echo "      Install qemu-efi-aarch64 (Debian/Ubuntu) or set EDK2_FIRMWARE=<path>."
endif
endif
endif

# A comma, for use inside $(subst ...) where a literal comma would split arguments.
, := ,

# ---------------------------------------------------------------------------
# A bootable SD card for the Raspberry Pi 4 (PRD 0004 RPI-5)
# ---------------------------------------------------------------------------

# The Pi's boot files, gathered in build/rpi4/boot/: the GPU firmware (fetched
# once, checked against board/rpi4-firmware.sha256), config.txt and the kernel.
SDCARD_DIR := $(BUILD)/boot

boot-files: all
ifneq ($(BOARD),rpi4)
	$(error the Pi's boot files are for the Raspberry Pi: add BOARD=rpi4)
endif
	@mkdir -p $(SDCARD_DIR)
	python3 tools/fetch_firmware.py --hashes board/rpi4-firmware.sha256 \
		--cache build/firmware-cache --out $(SDCARD_DIR)
	cp board/rpi4-config.txt $(SDCARD_DIR)/config.txt
	cp $(BIN) $(SDCARD_DIR)/kernel8.img

# Copy everything in build/rpi4/boot/ onto a FAT32-formatted SD card.
sdcard: boot-files
	@echo "Done: copy everything in $(SDCARD_DIR)/ onto a FAT32 SD card."

# ---------------------------------------------------------------------------
# A disk image for a USB stick or SD card (PRD 0008)
# ---------------------------------------------------------------------------

DISK_IMAGE := $(BUILD)/heniek.img

# The boot files as one ready-to-write disk: MBR + FAT32. Write it with
# balenaEtcher, Raspberry Pi Imager, or `make usb` (docs/usb.md).
image: boot-files
	python3 tools/make_disk_image.py --from $(SDCARD_DIR) --out $(DISK_IMAGE) --zip

# Check the image with independent tools, not our own code (TST-11), then
# boot the kernel taken back out of it (TST-12). Needs sfdisk, fsck.vfat and
# mtools (Debian/Ubuntu: fdisk dosfstools mtools).
IMAGE_CHECK_DIR := $(BUILD)/image-check

image-check: image
	@mkdir -p $(IMAGE_CHECK_DIR)
	@# One bootable FAT32 (type c) partition, from 1 MiB to the end of 64 MiB.
	sfdisk --dump $(DISK_IMAGE) | grep -E 'start= *2048, size= *129024, type=c, bootable'
	@# The file system is consistent (-n: only look, never repair).
	dd if=$(DISK_IMAGE) of=$(IMAGE_CHECK_DIR)/partition.img bs=1M skip=1 status=none
	fsck.vfat -n $(IMAGE_CHECK_DIR)/partition.img
	@# Every boot file is there, with the same bytes as the folder it came from.
	cd $(SDCARD_DIR) && find . -type f | sort | while read -r file; do \
		mcopy -n -i $(abspath $(DISK_IMAGE))@@1M "::$${file#.}" $(abspath $(IMAGE_CHECK_DIR))/copy \
			&& cmp "$$file" $(abspath $(IMAGE_CHECK_DIR))/copy || exit 1; \
	done
	@# Building again gives the same bytes (IMG-5).
	python3 tools/make_disk_image.py --from $(SDCARD_DIR) --out $(IMAGE_CHECK_DIR)/heniek.img
	cmp $(DISK_IMAGE) $(IMAGE_CHECK_DIR)/heniek.img
	@# The kernel from the image boots and passes the Pi tests.
	mcopy -n -i $(DISK_IMAGE)@@1M ::/kernel8.img $(IMAGE_CHECK_DIR)/kernel8.img
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(IMAGE_CHECK_DIR)/kernel8.img" $(MAIN_CASES)
	@echo "image-check: OK"

# Write the image to a USB stick. Without DISK=..., lists the external disks.
# Works from any BOARD setting: the stick is always for the Pi (0008 D2).
RPI4_BUILD := build/rpi4$(if $(filter gnu,$(TOOLCHAIN)),-gnu)

usb:
	$(MAKE) --no-print-directory BOARD=rpi4 image
	python3 tools/write_image.py --image $(RPI4_BUILD)/heniek.img \
		$(if $(DISK),--disk $(DISK)) $(if $(FORCE),--force)

# ---------------------------------------------------------------------------
# Parallels Desktop (PRD 0007): `make parallels` from any board setting
# ---------------------------------------------------------------------------

PARALLELS_BUILD  := build/parallels$(if $(filter gnu,$(TOOLCHAIN)),-gnu)
PARALLELS_SOCKET ?= /tmp/heniek-serial.sock
PARALLELS_VM     ?= $(HOME)/Parallels/Heniek.pvm

# Rebuild the boot image in place, start the VM if needed, and connect.
parallels:
	$(MAKE) --no-print-directory BOARD=parallels all
	python3 tools/parallels.py run --vm "$(PARALLELS_VM)" --socket $(PARALLELS_SOCKET)

# Print the one-time VM setup steps, with the real paths filled in.
parallels-setup:
	$(MAKE) --no-print-directory BOARD=parallels all
	@python3 tools/parallels.py setup --iso $(PARALLELS_BUILD)/heniek.iso \
		--socket $(PARALLELS_SOCKET) --vm "$(PARALLELS_VM)"

# ---------------------------------------------------------------------------
# Budgets and conventions
# ---------------------------------------------------------------------------

size: all
	@$(SIZE) $(ELF)
	@bytes=$$(wc -c < $(BIN)); \
	echo "$(BIN_NAME): $$bytes bytes (budget for $(MILESTONE): $(SIZE_BUDGET))"; \
	if [ $$bytes -gt $(SIZE_BUDGET) ]; then echo "OVER BUDGET"; exit 1; fi
ifeq ($(BOARD),parallels)
	@# The loader's own code and data: text + data of its objects, without the kernel.
	@bytes=$$($(SIZE) -t $(EFI_OBJS) | tail -1 | awk '{print $$1 + $$2}'); \
	echo "EFI loader: $$bytes bytes without the kernel (budget: $(LOADER_BUDGET))"; \
	if [ $$bytes -gt $(LOADER_BUDGET) ]; then echo "OVER BUDGET"; exit 1; fi
endif

CODE_PATHS := $(wildcard cpu board drivers kernel lib user efi) linker.ld

loc:
	python3 tools/count_lines.py --max $(LINE_BUDGET) $(CODE_PATHS)

lint:
	python3 tools/check_headers.py

clean:
	rm -rf build
