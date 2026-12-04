# Windows runner

The updater is verified on a Windows Server 2025 Standard Evaluation VM on
Bob. The VM is a direct QEMU machine, not libvirt, because Bob has QEMU and
swtpm but no libvirt stack.

## VM

```text
~/.hermes/vms/windows-runner/
├── disk.qcow2
├── iso/WindowsServer2025.iso
├── autounattend.img
├── id_ed25519
├── credentials.txt
├── run-vm.sh
├── stop-vm.sh
└── sync-source.sh
```

Start and stop from Bob:

```bash
cd ~/.hermes/vms/windows-runner
./run-vm.sh
./stop-vm.sh
```

The VM has 4 vCPU, 5 GiB RAM, and a 40 GiB sparse disk. Keep it stopped when
not testing because Bob has other workloads.

SSH access:

```bash
ssh -i ~/.hermes/vms/windows-runner/id_ed25519 -p 2222 \
  Administrator@127.0.0.1
```

RDP is forwarded to `127.0.0.1:3389`.

## Toolchain

* Windows Server 2025 Standard Evaluation, build 26100, x64
* Rust 1.100.1, `x86_64-pc-windows-gnu`
* w64devkit 2.11.0, GCC 16.2.0
* source at `C:\runner\src`

The w64devkit archive does not include `libgcc_eh.a`, which the Rust GNU
target requests. The runner setup copies `libgcc.a` to `libgcc_eh.a` in the
w64devkit GCC directory. This is only a local runner workaround.

## Test and sync

```bash
~/.hermes/vms/windows-runner/sync-source.sh
ssh -i ~/.hermes/vms/windows-runner/id_ed25519 -p 2222 \
  Administrator@127.0.0.1 'cmd /c cd /d C:\runner\src && cargo test'
```

The first Windows run found a file URL bug: `file:///C:/...` reached Win32
with a leading slash. The updater now normalizes that path on Windows.

## Results

```text
cargo test: updater 5 passed, launcher 2 passed on Windows
cargo test: launcher 2 passed on Linux
cargo build --release: OK
```

The Windows launcher tests compile tiny fixture executables at test time. They
verify that the launcher returns immediately after the app closes and applies
a pending update only after the app exits. The Unix test suite covers the same
launcher flow with shell fixtures.

The Windows Server evaluation is a 180-day test installation, not a
production environment.
