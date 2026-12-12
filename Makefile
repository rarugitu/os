# Makefile — build, run and test Grazie
#
# Everyday commands:
#   make            build the kernel for the default board (qemu-virt)
#   make run        build and boot it in QEMU (quit QEMU with Ctrl-A, then x)
#   make test       boot it headless and run the automated tests
#   make gdb        boot paused, waiting for a debugger
#   make size       check the image against the size budget (PRD 0000)
#   make loc        count lines of code against the line budget
#   make lint       check the educational conventions (PRD 0006)
#   make clean      delete everything that was built
#
# Settings you can change on the command line, e.g. `make run BOARD=rpi4`:
#   BOARD=qemu-virt|rpi4      which machine to build for
#   TOOLCHAIN=llvm|gnu        clang + ld.lld (default) or GCC + GNU ld
#   CROSS=aarch64-linux-gnu-  prefix of the GNU tools (TOOLCHAIN=gnu only)
#   KERNEL_TEST=brk|abort     build a test kernel that crashes on purpose
#
# Everything is built into build/<board>/, never next to the sources.

# ---------------------------------------------------------------------------
# Settings
# ---------------------------------------------------------------------------

BOARD     ?= qemu-virt
TOOLCHAIN ?= llvm

# The milestone we are working on decides the size budgets (PRD 0000).
MILESTONE := M2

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
else
  SIZE_BUDGET := 24576
  LINE_BUDGET := 2000
endif

# ---------------------------------------------------------------------------
# Toolchain: which compiler, linker and helpers to use (BLD-1)
# ---------------------------------------------------------------------------

ifeq ($(TOOLCHAIN),llvm)
  # clang can compile for any target; --target says "64-bit ARM, no OS".
  CC      := clang --target=aarch64-none-elf
  LD      := ld.lld
  OBJCOPY := llvm-objcopy
  SIZE    := llvm-size
else ifeq ($(TOOLCHAIN),gnu)
  # GCC needs a separate cross compiler per target; CROSS is its name prefix.
  # On an ARM64 Linux machine the native tools work too: make TOOLCHAIN=gnu CROSS=
  CROSS   ?= aarch64-none-elf-
  CC      := $(CROSS)gcc
  LD      := $(CROSS)ld
  OBJCOPY := $(CROSS)objcopy
  SIZE    := $(CROSS)size
else
  $(error TOOLCHAIN must be llvm or gnu)
endif

# ---------------------------------------------------------------------------
# Board settings: load address, extra source files, how QEMU emulates it
# ---------------------------------------------------------------------------

ifeq ($(BOARD),qemu-virt)
  KERNEL_BASE  := 0x40080000
  BOARD_SRCS   :=
  QEMU_MACHINE := -M virt -cpu cortex-a72 -smp 1 -m 128M
  QEMU_IMAGE    = $(ELF)
else
  $(error Unknown BOARD '$(BOARD)'. Known boards: qemu-virt)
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
CFLAGS += -DBOARD_HEADER='"board/$(BOARD).h"' -DGRAZIE_VERSION='"$(VERSION)"'
ifeq ($(TOOLCHAIN),gnu)
  # Stop GCC from turning our memset() loop into a call to memset() itself.
  CFLAGS += -fno-tree-loop-distribute-patterns
endif
ifneq ($(KERNEL_TEST),)
  # KERNEL_TEST=brk becomes the C macro KERNEL_TEST_BRK (see kernel/main.c).
  CFLAGS += -DKERNEL_TEST_$(shell echo $(KERNEL_TEST) | tr a-z A-Z)
endif

LDFLAGS := -nostdlib --gc-sections -z max-page-size=4096 -T linker.ld \
           --defsym=KERNEL_BASE=$(KERNEL_BASE)

# ---------------------------------------------------------------------------
# Source files, listed by hand so you can see the whole kernel at a glance
# ---------------------------------------------------------------------------

KERNEL_SRCS := \
	cpu/boot.S \
	cpu/vectors.S \
	cpu/exceptions.c \
	board/$(BOARD).c \
	drivers/uart.c \
	kernel/main.c \
	kernel/console.c \
	kernel/panic.c \
	kernel/syscall.c \
	lib/printf.c \
	lib/string.c \
	user/shell.c \
	user/commands.c \
	user/print.c \
	$(BOARD_SRCS)

# Each board, toolchain and test variant gets its own build directory, so
# they never mix: build/qemu-virt, build/qemu-virt-gnu, build/qemu-virt-test-brk, ...
BASE_BUILD := build/$(BOARD)$(if $(filter gnu,$(TOOLCHAIN)),-gnu)
BUILD      := $(BASE_BUILD)$(if $(KERNEL_TEST),-test-$(KERNEL_TEST))
ELF   := $(BUILD)/kernel.elf
BIN   := $(BUILD)/kernel.bin

# build/qemu-virt/cpu/boot.o for cpu/boot.S, and so on.
KERNEL_OBJS := $(patsubst %,$(BUILD)/%.o,$(basename $(KERNEL_SRCS)))

# ---------------------------------------------------------------------------
# Build rules
# ---------------------------------------------------------------------------

.PHONY: all run gdb test size loc lint clean

all: $(ELF) $(BIN)

# Compile one C file. -MMD writes a .d file listing the headers it used, so
# changing a header rebuilds everything that includes it.
$(BUILD)/%.o: %.c Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

# Assemble one .S file (capital S: it goes through the C preprocessor first).
$(BUILD)/%.o: %.S Makefile
	@mkdir -p $(dir $@)
	$(CC) $(CFLAGS) -MMD -c $< -o $@

# Link everything into an ELF file: the format QEMU and debuggers understand.
$(ELF): $(KERNEL_OBJS) linker.ld
	$(LD) $(LDFLAGS) $(KERNEL_OBJS) -o $@

# Strip the ELF down to the raw bytes that go into memory: the "flat binary".
# This is what a Raspberry Pi loads, and what the size budget measures.
$(BIN): $(ELF)
	$(OBJCOPY) -O binary $< $@

-include $(KERNEL_OBJS:.o=.d)

# ---------------------------------------------------------------------------
# Running and debugging
# ---------------------------------------------------------------------------

QEMU := qemu-system-aarch64
# -nic none: no network card (Grazie has no network driver, and QEMU's
#            default card needs extra firmware files).
# -no-reboot: when the guest resets, exit QEMU instead of booting again.
QEMU_COMMON := $(QEMU_MACHINE) -nic none -no-reboot

# Interactive: the serial console is your terminal. Ctrl-A then x quits.
run: all
	$(QEMU) $(QEMU_COMMON) -nographic -kernel $(QEMU_IMAGE)

# Start paused (-S) with a GDB server on port 1234 (-s).
gdb: all
	@echo "In another terminal run:"
	@echo "  gdb-multiarch $(ELF) -ex 'target remote :1234' -ex 'break kmain' -ex continue"
	$(QEMU) $(QEMU_COMMON) -nographic -s -S -kernel $(QEMU_IMAGE)

# ---------------------------------------------------------------------------
# Tests (PRD 0003): each case file boots a fresh QEMU and checks the output.
# ---------------------------------------------------------------------------

# For tests the serial console is plain stdin/stdout (no Ctrl-A handling).
TEST_QEMU := $(QEMU) $(QEMU_COMMON) -display none -serial stdio -monitor none -kernel
RUN_TESTS := python3 tests/run.py

test: all
	$(MAKE) --no-print-directory KERNEL_TEST=brk all
	$(MAKE) --no-print-directory KERNEL_TEST=abort all
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(ELF)" tests/boot.txt tests/shell.txt tests/reboot.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-brk/kernel.elf" tests/crash_brk.txt
	$(RUN_TESTS) --cmd "$(TEST_QEMU) $(BASE_BUILD)-test-abort/kernel.elf" tests/crash_abort.txt
	@# The same kernel, started at EL2 like on a Raspberry Pi (TST-7).
	$(RUN_TESTS) --cmd "$(subst -M virt,-M virt$(,)virtualization=on,$(TEST_QEMU)) $(ELF)" tests/boot_el2.txt

# A comma, for use inside $(subst ...) where a literal comma would split arguments.
, := ,

# ---------------------------------------------------------------------------
# Budgets and conventions
# ---------------------------------------------------------------------------

size: all
	@$(SIZE) $(ELF)
	@bytes=$$(wc -c < $(BIN)); \
	echo "kernel.bin: $$bytes bytes (budget for $(MILESTONE): $(SIZE_BUDGET))"; \
	if [ $$bytes -gt $(SIZE_BUDGET) ]; then echo "OVER BUDGET"; exit 1; fi

CODE_PATHS := $(wildcard cpu board drivers kernel lib user) linker.ld

loc:
	python3 tools/count_lines.py --max $(LINE_BUDGET) $(CODE_PATHS)

lint:
	python3 tools/check_headers.py

clean:
	rm -rf build
