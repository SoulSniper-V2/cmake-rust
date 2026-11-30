# Performance

Measurements compare the Rust candidate with the pinned Kitware CMake 4.1.0
oracle.  Wall time and peak RSS are measured with `/usr/bin/time -v`; each
median is over three runs.  `configuring` and `generating` are CMake's own
reported phase times where available.

## Machine

- Host: `arushserver`
- CPU: 12th Gen Intel Core i7-12700H, 20 logical CPUs
- Kernel: Linux 6.8.0-147-generic x86_64
- Date: 2026-11-30
- Oracle: `/tmp/cmake-rust-validation.hSLgEZHR/kitware-reference/bin/cmake`
- Baseline candidate: commit `f21b613` (`main`), staged with
  `scripts/conformance/stage-candidate.sh target/release/cmake /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613`

## Benchmark commands

The baseline was collected with:

```sh
cargo build --release --locked
scripts/conformance/stage-candidate.sh target/release/cmake \
  /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613
python3 scripts/perf_benchmark.py \
  --candidate /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613/bin/cmake \
  --repetitions 3 \
  --json /tmp/cmake-rust-validation.hSLgEZHR/perf-main-f21b613.json \
  --work /tmp/cmake-rust-validation.hSLgEZHR/perf-work
```

The project benchmark performs a fresh Ninja configure, a no-change
reconfigure in the same tree, and `ninja -n` in that tree, three times for
each side.  LLVM uses the arguments in `scripts/llvm-configure.sh` with
source `/tmp/cmake-rust-validation.hSLgEZHR/llvm-project/llvm`; Kitware
CMake self-configure uses `scripts/kitware-configure.sh` arguments with
source `/tmp/cmake-rust-validation.hSLgEZHR/kitware`.  Script benchmarks run
`cmake -P benchmarks/<name>.cmake` with a reduced `PATH`.

## Baseline (`f21b613`)

### LLVM + clang Ninja configure

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| fresh configure | 8.04 | 11.55 | 1.44x | 347.5 MiB | 905.1 MiB |
| no-change reconfigure | 4.04 | 8.57 | 2.12x | 340.0 MiB | 858.2 MiB |
| `ninja -n` no-op | 0.27 | 0.27 | 1.00x | 88.5 MiB | 88.8 MiB |

CMake-reported phase medians:

| measurement | oracle configuring (s) | oracle generating (s) | candidate configuring (s) | candidate generating (s) |
|---|---:|---:|---:|---:|
| fresh configure | 6.0 | 1.8 | 5.6 | 5.9 |
| no-change reconfigure | 2.0 | 1.8 | 2.5 | 5.9 |

### Kitware CMake self-configure (Ninja)

| measurement | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| fresh configure | 19.95 | 15.05 | 0.75x | 84.8 MiB | 84.9 MiB |
| no-change reconfigure | 0.67 | 0.72 | 1.07x | 38.5 MiB | 47.5 MiB |
| `ninja -n` no-op | 0.02 | 0.01 | 0.50x | 9.1 MiB | 9.1 MiB |

CMake-reported phase medians:

| measurement | oracle configuring (s) | oracle generating (s) | candidate configuring (s) | candidate generating (s) |
|---|---:|---:|---:|---:|
| fresh configure | 19.9 | 0.1 | 14.8 | 0.2 |
| no-change reconfigure | 0.6 | 0.1 | 0.5 | 0.2 |

### Loop-heavy script benchmarks

| script | oracle wall (s) | candidate wall (s) | candidate/oracle | oracle peak RSS | candidate peak RSS |
|---|---:|---:|---:|---:|---:|
| `list-loop.cmake` | 0.84 | 0.89 | 1.06x | 12.8 MiB | 7.7 MiB |
| `regex-loop.cmake` | 0.22 | 0.19 | 0.86x | 12.7 MiB | 7.7 MiB |
| `string-loop.cmake` | 0.06 | 0.04 | 0.67x | 12.8 MiB | 7.7 MiB |

## Optimization log

No optimizations are included in the baseline above.
