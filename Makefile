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
#   KERNEL_TEST=brk|abort|stack  build a test kernel that crashes on purpose
#                                (also noscreen, baddesc, lostreport, hidparse: see the test target)
#                             (noscreen, Pi only: the GPU refuses a screen)
#   TEST_SYSCALLS=1           add the hidden `sctest` command to the shell
#   LOADER_DEBUG=1            the EFI loader runs efi/probe.rs first: it reports the
#                             ACPI tables, screen modes, PCI and USB devices
#   USB_DEBUG=1               the kernel prints what USB devices say: descriptors,
#                             port changes and every report (make parallels USB_DEBUG=1)
#   IDLE_DEBUG=1              every 2 s the kernel prints how it slept: wake-ups, time
#                             asleep and awake for each, USB events (PRD 0011)
#
# Heniek is written in Rust (with the few instructions that must be assembly
# inside Rust files, in `global_asm!`). There is no Cargo here: each of the
# three programs (the kernel, the shell, the EFI loader) is ONE call to the
# Rust compiler, `rustc`, on its root file, and you can read every flag below.
# rust-toolchain.toml says which Rust version and targets to use; rustup
# installs them on first use.
#
# Everything is built into build/<board>/, never next to the sources.

# ---------------------------------------------------------------------------
# Settings
# ---------------------------------------------------------------------------

BOARD ?= qemu-virt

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
# The EFI loader (PRD 0007), not counting the kernel it carries: 4 KiB in M5,
# 6 KiB from M6 on, for the Parallels screen and USB support (PRD 0008 D8).
LOADER_BUDGET := $(if $(filter M5,$(MILESTONE)),4096,6144)

# ---------------------------------------------------------------------------
# Toolchain: the Rust compiler, and LLVM's helpers (BLD-1)
# ---------------------------------------------------------------------------

RUSTC   := rustc
OBJCOPY := llvm-objcopy
SIZE    := llvm-size

# The compiler's "targets": what kind of machine and system to compile for.
#   aarch64-unknown-none-softfloat  64-bit ARM, no operating system, and no
#                                   floating-point/SIMD registers (we never turn
#                                   them on). The kernel and the shell.
#   aarch64-unknown-uefi            64-bit ARM, a UEFI application: the EFI
#                                   loader. The compiler writes its PE/COFF
#                                   header and relocations itself.
KERNEL_TARGET := aarch64-unknown-none-softfloat
EFI_TARGET    := aarch64-unknown-uefi

# Flags shared by all three programs:
#   --edition 2024     the version of the Rust language we write
#   -C opt-level=z     optimize for the smallest code (the size budget)
#   -C panic=abort     a panic stops (calls our panic handler); no unwinding
#   -C lto, codegen-units=1   optimize the whole program at once: smaller
#   -C debuginfo=2     debug information for gdb (not part of the flat image)
#   -D warnings        a warning fails the build, like -Werror in C
RUSTFLAGS := --edition 2024 -C opt-level=z -C panic=abort -C lto -C codegen-units=1 \
             -C debuginfo=2 -D warnings
# The kernel and the shell are linked at fixed addresses (no position-
# independent code), with our own linker scripts.
BARE_FLAGS := $(RUSTFLAGS) --target $(KERNEL_TARGET) -C relocation-model=static

# Settings reach the code as "cfg" flags: `--cfg board="rpi4"` makes
# `#[cfg(board = "rpi4")]` true. --check-cfg lists every name and value we
# use, so a typo like `#[cfg(board = "rpi")]` is an error, not silently false.
CHECK_CFG := --check-cfg 'cfg(board, values("qemu-virt", "rpi4", "parallels"))' \
             --check-cfg 'cfg(kernel_test, values("brk", "abort", "stack", "hidparse", \
                          "noscreen", "baddesc", "lostreport"))' \
             --check-cfg 'cfg(usb_debug, idle_debug, loader_debug, test_syscalls)'
KERNEL_CFG := --cfg 'board="$(BOARD)"' $(CHECK_CFG) \
              $(if $(KERNEL_TEST),--cfg 'kernel_test="$(KERNEL_TEST)"') \
              $(if $(USB_DEBUG),--cfg usb_debug) $(if $(IDLE_DEBUG),--cfg idle_debug)
USER_CFG   := $(CHECK_CFG) $(if $(TEST_SYSCALLS),--cfg test_syscalls)
EFI_CFG    := --cfg 'board="$(BOARD)"' $(CHECK_CFG) $(if $(LOADER_DEBUG),--cfg loader_debug)

# ---------------------------------------------------------------------------
# Board settings: load address, how QEMU emulates it
# ---------------------------------------------------------------------------

# KERNEL_BASE: where the kernel is loaded. USER_BASE: the 2 MiB block the
# shell runs in (M3). Both must agree with board/<name>.rs's memory map.
# BIN_NAME: the flat binary's file name. IMAGE_NAME: the file QEMU boots.
ifeq ($(BOARD),qemu-virt)
  KERNEL_BASE  := 0x40080000
  USER_BASE    := 0x40200000
  BIN_NAME     := kernel.bin
  IMAGE_NAME   := kernel.elf
  QEMU_MACHINE := -M virt -cpu cortex-a72 -smp 1 -m 128M
else ifeq ($(BOARD),rpi4)
  # The Pi's firmware loads "kernel8.img" (a flat binary) at 0x80000 (RPI-1).
  KERNEL_BASE  := 0x80000
  USER_BASE    := 0x200000
  BIN_NAME     := kernel8.img
  IMAGE_NAME   := kernel8.img
  QEMU_MACHINE := -M raspi4b
else ifeq ($(BOARD),parallels)
  # Started by UEFI through the EFI loader (efi/), which copies the kernel to
  # KERNEL_BASE. RAM starts at 1 GiB as on QEMU virt, so the addresses match.
  KERNEL_BASE  := 0x40080000
  USER_BASE    := 0x40200000
  BIN_NAME     := kernel.bin
  IMAGE_NAME   := heniek.iso
  NO_QEMU      := QEMU can't emulate a Parallels VM: use make parallels (docs/parallels.md)
else
  $(error Unknown BOARD '$(BOARD)'. Known boards: qemu-virt rpi4 parallels)
endif

# Each board and test variant gets its own build directory, so they never
# mix: build/qemu-virt, build/qemu-virt-test-brk, ...
BASE_BUILD := build/$(BOARD)
BUILD      := $(BASE_BUILD)$(if $(KERNEL_TEST),-test-$(KERNEL_TEST))$(if $(TEST_SYSCALLS),-test-syscalls)
ELF        := $(BUILD)/kernel.elf
BIN        := $(BUILD)/$(BIN_NAME)
QEMU_IMAGE := $(BUILD)/$(IMAGE_NAME)
USER_ELF   := $(BUILD)/user.elf
USER_BIN   := $(BUILD)/user.bin

# The EFI loader (PRD 0007): a UEFI program that carries the kernel. Built for
# boards started by UEFI (parallels), and for qemu-virt to test it.
EFI_APP  := $(BUILD)/BOOTAA64.EFI
ESP_IMG  := $(BUILD)/esp.img
BOOT_ISO := $(BUILD)/heniek.iso

# ---------------------------------------------------------------------------
# Build rules
# ---------------------------------------------------------------------------

.PHONY: all run run-screen gdb test size loc lint clean sdcard boot-files image image-check usb efi parallels parallels-setup

all: $(ELF) $(BIN) $(if $(filter parallels,$(BOARD)),$(BOOT_ISO))

# Settings that change what is compiled but aren't files, so make can't see
# them change: USB_DEBUG and IDLE_DEBUG (the kernel), LOADER_DEBUG (the EFI
# loader). Each little file holds the current values and is rewritten only when
# they change; the programs depend on it, so switching a setting rebuilds them.
KERNEL_SETTINGS := $(BUILD)/kernel-settings.txt
EFI_SETTINGS    := $(BUILD)/efi-settings.txt
ifeq ($(filter clean,$(MAKECMDGOALS)),)
  $(shell mkdir -p $(BUILD) && echo 'USB_DEBUG=$(USB_DEBUG) IDLE_DEBUG=$(IDLE_DEBUG)' | \
          cmp -s - $(KERNEL_SETTINGS) || echo 'USB_DEBUG=$(USB_DEBUG) IDLE_DEBUG=$(IDLE_DEBUG)' > $(KERNEL_SETTINGS))
  $(shell mkdir -p $(BUILD) && echo 'LOADER_DEBUG=$(LOADER_DEBUG)' | \
          cmp -s - $(EFI_SETTINGS) || echo 'LOADER_DEBUG=$(LOADER_DEBUG)' > $(EFI_SETTINGS))
endif

# Every rustc call also writes a ".d" file listing every source file it read
# (--emit dep-info). Including those files below tells make to rebuild a
# program when any of its files changes, without listing them by hand.

# Step 1: build the shell on its own, linked to run at USER_BASE. If it calls
# a kernel function, this fails: user code can't reach the kernel (BLD-5).
$(USER_ELF): user/main.rs user/user.ld Makefile
	@mkdir -p $(dir $@)
	$(RUSTC) $(BARE_FLAGS) $(USER_CFG) --crate-type bin --crate-name user \
		-C link-arg=-Tuser/user.ld -C link-arg=--defsym=USER_BASE=$(USER_BASE) \
		--emit link=$@,dep-info=$(BUILD)/user.d user/main.rs

# Step 2: the shell's raw bytes, ready to be embedded in the kernel.
$(USER_BIN): $(USER_ELF)
	$(OBJCOPY) -O binary $< $@

# Step 3: the kernel, with the shell's bytes inside (kernel/user_loader.rs
# reads the file named by HENIEK_USER_IMAGE with include_bytes!).
$(ELF): kernel/main.rs linker.ld $(USER_BIN) $(KERNEL_SETTINGS) Makefile
	HENIEK_USER_IMAGE=$(abspath $(USER_BIN)) HENIEK_VERSION=$(VERSION) \
	$(RUSTC) $(BARE_FLAGS) $(KERNEL_CFG) --crate-type bin --crate-name kernel \
		-C link-arg=-Tlinker.ld -C link-arg=--defsym=KERNEL_BASE=$(KERNEL_BASE) \
		-C link-arg=--defsym=USER_BASE=$(USER_BASE) \
		--emit link=$@,dep-info=$(BUILD)/kernel.d kernel/main.rs

# Step 4: strip the ELF down to the raw bytes that go into memory: the "flat
# binary". This is what a Raspberry Pi loads, and what the size budget measures.
$(BIN): $(ELF)
	$(OBJCOPY) -O binary $< $@

# ---- The EFI loader and boot images (PRD 0007) ----

# The loader carries the flat kernel binary (efi/loader.rs reads the file named
# by HENIEK_KERNEL_IMAGE with include_bytes!), as the kernel carries the shell.
# The UEFI target makes a complete PE/COFF program, BOOTAA64.EFI, by itself.
# Two options for its linker (lld-link, which speaks Windows' dialect):
#   /DEBUG:NONE  no separate .pdb debug file (no tool here reads it)
#   /Brepro      no time stamp in the header: the same bytes on every build
$(EFI_APP): efi/loader.rs $(BIN) $(EFI_SETTINGS) Makefile
	@mkdir -p $(dir $@)
	HENIEK_KERNEL_IMAGE=$(abspath $(BIN)) HENIEK_KERNEL_BASE=$(KERNEL_BASE) \
	HENIEK_USER_BASE=$(USER_BASE) \
	$(RUSTC) $(RUSTFLAGS) --target $(EFI_TARGET) $(EFI_CFG) --crate-type bin \
		-C link-arg=/DEBUG:NONE -C link-arg=/Brepro \
		--crate-name BOOTAA64 --emit link=$@,dep-info=$(BUILD)/efi-loader.d efi/loader.rs

# A FAT image and a bootable ISO with \EFI\BOOT\BOOTAA64.EFI on them.
$(BOOT_ISO): $(EFI_APP) tools/make_boot_image.py
	python3 tools/make_boot_image.py --efi $(EFI_APP) --fat $(ESP_IMG) --iso $(BOOT_ISO)

efi: $(BOOT_ISO)

-include $(BUILD)/user.d $(BUILD)/kernel.d $(BUILD)/efi-loader.d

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
usb:
	$(MAKE) --no-print-directory BOARD=rpi4 image
	python3 tools/write_image.py --image build/rpi4/heniek.img \
		$(if $(DISK),--disk $(DISK)) $(if $(FORCE),--force)

# ---------------------------------------------------------------------------
# Parallels Desktop (PRD 0007): `make parallels` from any board setting
# ---------------------------------------------------------------------------

PARALLELS_SOCKET ?= /tmp/heniek-serial.sock
PARALLELS_VM     ?= $(HOME)/Parallels/Heniek.pvm

# Rebuild the boot image in place, start the VM if needed, and connect.
parallels:
	$(MAKE) --no-print-directory BOARD=parallels all
	python3 tools/parallels.py run --vm "$(PARALLELS_VM)" --socket $(PARALLELS_SOCKET)

# Print the one-time VM setup steps, with the real paths filled in.
parallels-setup:
	$(MAKE) --no-print-directory BOARD=parallels all
	@python3 tools/parallels.py setup --iso build/parallels/heniek.iso \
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
	@# The loader's own bytes: the whole program, minus the kernel it carries.
	@bytes=$$(( $$(wc -c < $(EFI_APP)) - $$(wc -c < $(BIN)) )); \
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
