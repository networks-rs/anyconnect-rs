#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
export LANG=C

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
PACKAGES_DIR=${OHOS_QEMU_PACKAGES_DIR:-/Volumes/PSSD/qemu/packages}
HDC=${HDC:-$(command -v hdc 2>/dev/null || true)}
PORT=${OHOS_QEMU_HDC_PORT:-5556}
TARGETS=${OHOS_TARGETS:-"armv7-unknown-linux-ohos aarch64-unknown-linux-ohos x86_64-unknown-linux-ohos"}
LOG_DIR="$ROOT/target/ohos-qemu"

fail() {
  echo "anyconnect-rs OHOS QEMU: $*" >&2
  exit 1
}

[[ -x "$HDC" ]] || fail "set HDC or add hdc to PATH"
[[ -d "$PACKAGES_DIR" ]] || fail "QEMU package directory does not exist: $PACKAGES_DIR"
mkdir -p "$LOG_DIR"

if [[ "${OHOS_QEMU_SKIP_BUILD:-0}" != 1 ]]; then
  # shellcheck disable=SC2086
  "$ROOT/scripts/verify-ohos.sh" $TARGETS
fi

QEMU_PID=''
TEMP_DIR=''
SERIAL="127.0.0.1:$PORT"

cleanup() {
  "$HDC" tconn "$SERIAL" -remove >/dev/null 2>&1 || true
  if [[ -n "$QEMU_PID" ]]; then
    kill "$QEMU_PID" >/dev/null 2>&1 || true
    for _ in $(seq 1 20); do
      kill -0 "$QEMU_PID" >/dev/null 2>&1 || break
      sleep 0.1
    done
    kill -9 "$QEMU_PID" >/dev/null 2>&1 || true
  fi
  if [[ -n "$TEMP_DIR" ]]; then
    rm -rf "$TEMP_DIR"
  fi
  QEMU_PID=''
  TEMP_DIR=''
}
trap cleanup EXIT INT TERM

find_qemu() {
  local variable=$1
  local command_name=$2
  local configured=${!variable:-}
  if [[ -n "$configured" ]]; then
    [[ -x "$configured" ]] || fail "$variable is not executable: $configured"
    printf '%s\n' "$configured"
    return
  fi
  command -v "$command_name" 2>/dev/null || fail "install $command_name or set $variable"
}

prepare_images() {
  local package_name=$1
  local package="$PACKAGES_DIR/$package_name"
  local archive="$package.tar.gz"
  if [[ -d "$package/images" ]]; then
    IMAGE_DIR="$package/images"
    return
  fi
  [[ -f "$archive" ]] || fail "QEMU package not found: $package or $archive"
  TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/anyconnect-ohos-qemu.XXXXXX")
  tar -xf "$archive" -C "$TEMP_DIR"
  IMAGE_DIR="$TEMP_DIR/$package_name/images"
  [[ -d "$IMAGE_DIR" ]] || fail "archive does not contain $package_name/images"
}

start_armv7() {
  local qemu
  qemu=$(find_qemu QEMU_SYSTEM_ARM qemu-system-arm)
  "$qemu" -accel tcg,thread=multi -M virt,highmem=off -cpu cortex-a7 \
    -smp 4 -m 3072 -snapshot \
    -kernel "$IMAGE_DIR/zImage" -initrd "$IMAGE_DIR/ramdisk.img" \
    -device virtio-gpu-device,xres=800,yres=500 -display none -monitor none \
    -serial "file:$QEMU_LOG" -device virtio-mouse-device \
    -device virtio-keyboard-device -rtc base=localtime,clock=host \
    -netdev "user,id=net0,hostfwd=tcp::$PORT-:5555" \
    -device virtio-net-device,netdev=net0,mac=12:22:33:44:55:67 \
    -drive "if=none,file=$IMAGE_DIR/updater.img,format=raw,id=updater" \
    -device virtio-blk-device,drive=updater,serial=updater \
    -drive "if=none,file=$IMAGE_DIR/system.img,format=raw,id=system" \
    -device virtio-blk-device,drive=system,serial=system \
    -drive "if=none,file=$IMAGE_DIR/vendor.img,format=raw,id=vendor" \
    -device virtio-blk-device,drive=vendor,serial=vendor \
    -drive "if=none,file=$IMAGE_DIR/sys_prod.img,format=raw,id=sys_prod" \
    -device virtio-blk-device,drive=sys_prod,serial=sys_prod \
    -drive "if=none,file=$IMAGE_DIR/chip_prod.img,format=raw,id=chip_prod" \
    -device virtio-blk-device,drive=chip_prod,serial=chip_prod \
    -drive "if=none,file=$IMAGE_DIR/userdata.img,format=raw,id=userdata" \
    -device virtio-blk-device,drive=userdata,serial=userdata \
    -append "$ARM_BOOT_ARGS" -daemonize -pidfile "$PID_FILE"
}

start_arm64() {
  local qemu
  local -a acceleration
  qemu=$(find_qemu QEMU_SYSTEM_AARCH64 qemu-system-aarch64)
  if [[ $(uname -s) == Darwin ]] && "$qemu" -accel help 2>&1 | grep -q hvf; then
    acceleration=(-accel hvf)
  else
    acceleration=(-accel tcg,thread=multi)
  fi
  "$qemu" "${acceleration[@]}" -M virt -cpu cortex-a57 -smp 4 -m 4096 \
    -snapshot -kernel "$IMAGE_DIR/Image" -initrd "$IMAGE_DIR/ramdisk.img" \
    -device virtio-gpu-pci,xres=800,yres=500 -display none -monitor none \
    -serial "file:$QEMU_LOG" -device virtio-mouse-pci \
    -device virtio-keyboard-pci -rtc base=localtime,clock=host \
    -netdev "user,id=net0,hostfwd=tcp::$PORT-:5555" \
    -device virtio-net-device,netdev=net0,mac=12:22:33:44:55:66 \
    -drive "if=none,file=$IMAGE_DIR/updater.img,format=raw,id=updater" \
    -device virtio-blk-device,drive=updater,serial=updater \
    -drive "if=none,file=$IMAGE_DIR/system.img,format=raw,id=system" \
    -device virtio-blk-device,drive=system,serial=system \
    -drive "if=none,file=$IMAGE_DIR/vendor.img,format=raw,id=vendor" \
    -device virtio-blk-device,drive=vendor,serial=vendor \
    -drive "if=none,file=$IMAGE_DIR/sys_prod.img,format=raw,id=sys_prod" \
    -device virtio-blk-device,drive=sys_prod,serial=sys_prod \
    -drive "if=none,file=$IMAGE_DIR/chip_prod.img,format=raw,id=chip_prod" \
    -device virtio-blk-device,drive=chip_prod,serial=chip_prod \
    -drive "if=none,file=$IMAGE_DIR/userdata.img,format=raw,id=userdata" \
    -device virtio-blk-device,drive=userdata,serial=userdata \
    -append "$ARM_BOOT_ARGS" -daemonize -pidfile "$PID_FILE"
}

start_x86_64() {
  local qemu
  local -a acceleration
  qemu=$(find_qemu QEMU_SYSTEM_X86_64 qemu-system-x86_64)
  if [[ -r /dev/kvm ]]; then
    acceleration=(-accel kvm)
  else
    acceleration=(-accel tcg,thread=multi)
  fi
  "$qemu" -machine q35 "${acceleration[@]}" -cpu max -smp 4 -m 4096 \
    -snapshot -kernel "$IMAGE_DIR/bzImage" -initrd "$IMAGE_DIR/ramdisk.img" \
    -device virtio-gpu-pci,xres=800,yres=500 -display none -monitor none \
    -serial "file:$QEMU_LOG" -device virtio-mouse-pci \
    -device virtio-keyboard-pci \
    -netdev "user,id=net0,hostfwd=tcp::$PORT-:5555" \
    -device virtio-net-pci,netdev=net0 \
    -drive "if=none,file=$IMAGE_DIR/updater.img,format=raw,id=updater" \
    -device virtio-blk-pci,drive=updater,serial=updater \
    -drive "if=none,file=$IMAGE_DIR/system.img,format=raw,id=system" \
    -device virtio-blk-pci,drive=system,serial=system \
    -drive "if=none,file=$IMAGE_DIR/vendor.img,format=raw,id=vendor" \
    -device virtio-blk-pci,drive=vendor,serial=vendor \
    -drive "if=none,file=$IMAGE_DIR/sys_prod.img,format=raw,id=sys_prod" \
    -device virtio-blk-pci,drive=sys_prod,serial=sys_prod \
    -drive "if=none,file=$IMAGE_DIR/chip_prod.img,format=raw,id=chip_prod" \
    -device virtio-blk-pci,drive=chip_prod,serial=chip_prod \
    -drive "if=none,file=$IMAGE_DIR/userdata.img,format=raw,id=userdata" \
    -device virtio-blk-pci,drive=userdata,serial=userdata \
    -append "$X86_BOOT_ARGS" -daemonize -pidfile "$PID_FILE"
}

ARM_BOOT_ARGS='default_boot_device=a003e00.virtio_mmio sn=0023456789 ip=dhcp loglevel=4 console=ttyAMA0,115200 init=/bin/init ohos.boot.hardware=virt root=/dev/ram0 rw ohos.required_mount.system=/dev/block/vde@/usr@ext4@ro,barrier=1@wait,required ohos.required_mount.vendor=/dev/block/vdd@/vendor@ext4@ro,barrier=1@wait,required ohos.required_mount.sys_prod=/dev/block/vdc@/sys_prod@ext4@rw,barrier=1@wait,required ohos.required_mount.chip_prod=/dev/block/vdb@/chip_prod@ext4@rw,barrier=1@wait,required ohos.required_mount.data=/dev/block/vda@/data@ext4@nosuid,nodev,noatime,barrier=1,data=ordered,noauto_da_alloc@wait,reservedsize=104857600'
X86_BOOT_ARGS='console=ttyS0,115200 sn=0023456789 init=/bin/init hardware=virt root=/dev/ram0 rw ip=dhcp ohos.boot.hardware=virt ohos.required_mount.system=/dev/block/vdb@/usr@ext4@ro,barrier=1@wait,required ohos.required_mount.vendor=/dev/block/vdc@/vendor@ext4@ro,barrier=1@wait,required ohos.required_mount.sys_prod=/dev/block/vdd@/sys_prod@ext4@rw,barrier=1@wait,required ohos.required_mount.chip_prod=/dev/block/vde@/chip_prod@ext4@rw,barrier=1@wait,required ohos.required_mount.data=/dev/block/vdf@/data@ext4@nosuid,nodev,noatime,barrier=1,data=ordered,noauto_da_alloc@wait,reservedsize=104857600'

for target in $TARGETS; do
  cleanup
  case "$target" in
    armv7-unknown-linux-ohos)
      package_name=openharmony-qemu-armv7a-armv7a_virt
      expected_machine=armv7l
      start_function=start_armv7
      boot_attempts=${OHOS_QEMU_BOOT_ATTEMPTS:-90}
      ;;
    aarch64-unknown-linux-ohos)
      package_name=openharmony-qemu-arm64-arm64_virt
      expected_machine=aarch64
      start_function=start_arm64
      boot_attempts=${OHOS_QEMU_BOOT_ATTEMPTS:-90}
      ;;
    x86_64-unknown-linux-ohos)
      package_name=openharmony-qemu-x86_64-x86_64_virt
      expected_machine=x86_64
      start_function=start_x86_64
      # x86_64 uses TCG on non-Linux hosts and can take over three minutes
      # before HDC becomes available.
      boot_attempts=${OHOS_QEMU_BOOT_ATTEMPTS:-180}
      ;;
    *) fail "unsupported OpenHarmony target: $target" ;;
  esac

  echo "starting $target QEMU"
  prepare_images "$package_name"
  QEMU_LOG="$LOG_DIR/$target.log"
  PID_FILE="$LOG_DIR/$target.pid"
  rm -f "$QEMU_LOG" "$PID_FILE"
  "$start_function"
  QEMU_PID=$(cat "$PID_FILE")

  ready=0
  connected=0
  for _ in $(seq 1 "$boot_attempts"); do
    kill -0 "$QEMU_PID" >/dev/null 2>&1 || {
      tail -n 100 "$QEMU_LOG" >&2 || true
      fail "$target QEMU exited during boot"
    }
    if [[ "$connected" == 0 ]]; then
      "$HDC" tconn "$SERIAL" >/dev/null 2>&1 || true
      if "$HDC" list targets | grep -q "$SERIAL"; then
        connected=1
      fi
    fi
    if [[ "$connected" == 1 ]]; then
      machine=$("$HDC" -t "$SERIAL" shell uname -m 2>/dev/null | tr -d '\r')
      if [[ "$machine" == "$expected_machine" ]]; then
        ready=1
        break
      fi
    fi
    sleep 2
  done
  [[ "$ready" == 1 ]] || fail "$target QEMU did not expose HDC; see $QEMU_LOG"

  remote=/data/local/tmp/anyconnect-rs
  smoke="$ROOT/target/ohos-packages/$target/smoke"
  [[ -x "$smoke/anyconnect-tests" && -x "$smoke/client-tests" &&
      -x "$smoke/second-auth-e2e-tests" ]] ||
    fail "missing smoke binaries for $target"
  "$HDC" -t "$SERIAL" shell "rm -rf $remote && mkdir -p $remote"
  "$HDC" -t "$SERIAL" file send "$smoke/anyconnect-tests" "$remote/anyconnect-tests"
  "$HDC" -t "$SERIAL" file send "$smoke/client-tests" "$remote/client-tests"
  "$HDC" -t "$SERIAL" file send \
    "$smoke/second-auth-e2e-tests" "$remote/second-auth-e2e-tests"
  "$HDC" -t "$SERIAL" shell \
    "chmod 755 $remote/anyconnect-tests $remote/client-tests $remote/second-auth-e2e-tests && \
     $remote/anyconnect-tests && $remote/client-tests && \
     TMPDIR=$remote $remote/second-auth-e2e-tests --test-threads=1"
  echo "$target QEMU PASS (system libz.so)"
done

cleanup
trap - EXIT INT TERM
