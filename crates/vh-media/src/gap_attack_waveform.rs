use std::io::Read;

use super::read_peaks;

fn buffered_reference(samples: &[f32], bins: usize, trimmed: bool) -> Vec<f32> {
    if bins == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0.0; bins];
    }
    let n = samples.len();
    (0..bins)
        .map(|i| {
            let (start, end) = if trimmed {
                let start = (i * n) / bins;
                if start >= n {
                    return 0.0;
                }
                let end = (((i + 1) * n) / bins).clamp(start + 1, n);
                (start, end)
            } else {
                let width = (n / bins).max(1);
                let start = i * width;
                if start >= n {
                    return 0.0;
                }
                let end = ((i + 1) * width).min(n);
                (start, end)
            };
            samples[start..end]
                .iter()
                .fold(0.0_f32, |p, x| p.max(x.abs()))
                .min(1.0)
        })
        .collect()
}

struct FragmentedReader<'a> {
    data: &'a [u8],
    pos: usize,
    step: usize,
}

impl Read for FragmentedReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pos >= self.data.len() {
            return Ok(0);
        }
        let take = buf.len().min(self.step).min(self.data.len() - self.pos);
        buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

#[cfg(target_os = "linux")]
struct HugeStream {
    total_samples: usize,
    emitted: usize,
}

#[cfg(target_os = "linux")]
impl Read for HugeStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let cap = buf.len() / 4;
        if cap == 0 || self.emitted >= self.total_samples {
            return Ok(0);
        }
        let n = cap.min(self.total_samples - self.emitted);
        for i in 0..n {
            let sample_idx = self.emitted + i;
            let v = if sample_idx == self.total_samples - 1 {
                -0.75_f32
            } else {
                0.0_f32
            };
            buf[i * 4..(i + 1) * 4].copy_from_slice(&v.to_le_bytes());
        }
        self.emitted += n;
        Ok(n * 4)
    }
}

#[test]
fn gap_attack_read_peaks_exhaustive_exactness() {
    let mut seed = 0x9e37_79b9_u32;
    let mut next_f32 = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let raw = (seed as f32 / u32::MAX as f32) * 3.0 - 1.5;
        match seed % 37 {
            0 => f32::NAN,
            1 => -f32::NAN,
            2 => f32::INFINITY,
            3 => f32::NEG_INFINITY,
            4 => -0.0,
            5 => f32::MIN_POSITIVE * 0.5,
            _ => raw,
        }
    };

    for bins in [1, 2, 3, 4, 5, 7, 16, 32] {
        for n in [0, 1, 2, 3, 4, 5, 7, 15, 16, 17, 31, 33, 64] {
            let random: Vec<f32> = (0..n).map(|_| next_f32()).collect();
            let mut bytes: Vec<u8> = random.iter().copied().flat_map(f32::to_le_bytes).collect();
            // Add trailing unaligned bytes that must be ignored cleanly.
            bytes.extend_from_slice(&[0xff, 0x7f, 0x01][..n % 4]);
            for trimmed in [true, false] {
                let expected = buffered_reference(&random, bins, trimmed);
                let got = read_peaks(
                    FragmentedReader {
                        data: &bytes,
                        pos: 0,
                        step: 3,
                    },
                    bins,
                    trimmed,
                )
                .unwrap();
                assert_eq!(got, expected, "bins={bins} n={n} trimmed={trimmed}");
            }
        }
    }

    // Boundary impulses around 16 KiB read chunk (4096 samples) and 1 MiB spill (262144 samples).
    for n in [4095, 4096, 4097, 262_143, 262_144, 262_145, 300_003] {
        let mut samples = vec![0.0_f32; n];
        for idx in [
            0,
            1,
            4095.min(n - 1),
            4096.min(n - 1),
            n / 4 - 1,
            n / 4,
            n / 2,
            n - 2,
            n - 1,
        ] {
            samples[idx] = if idx % 3 == 0 {
                f32::NEG_INFINITY
            } else if idx % 3 == 1 {
                f32::NAN
            } else {
                -0.875
            };
        }
        let bytes: Vec<u8> = samples.iter().copied().flat_map(f32::to_le_bytes).collect();
        for trimmed in [true, false] {
            let expected = buffered_reference(&samples, 96, trimmed);
            let got = read_peaks(bytes.as_slice(), 96, trimmed).unwrap();
            assert_eq!(got, expected, "boundary n={n} trimmed={trimmed}");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn gap_attack_read_peaks_spill_cleanup_and_memory_bound() {
    const CHILD: &str = "CLIPNIC_GAP_PEAKS_SPILL_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_waveform::gap_attack_read_peaks_spill_cleanup_and_memory_bound",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("TMPDIR", tmp.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let leftover: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(
            leftover.is_empty(),
            "read_peaks left spill files in TMPDIR: {leftover:?}"
        );
        return;
    }

    // Stream 32 MiB (8,388,608 f32 samples) with a single known impulse in the final bin.
    let open_fds = || std::fs::read_dir("/proc/self/fd").unwrap().count();
    let peak_kib = || {
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|s| s.starts_with("VmHWM:"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<usize>()
            .unwrap()
    };

    let fds_before = open_fds();
    let mem_before = peak_kib();
    let peaks = read_peaks(
        HugeStream {
            total_samples: 8 * 1024 * 1024,
            emitted: 0,
        },
        96,
        true,
    )
    .unwrap();
    let mem_growth = peak_kib().saturating_sub(mem_before);
    let fds_after = open_fds();

    let mut expected = vec![0.0_f32; 96];
    expected[95] = 0.75;
    assert_eq!(peaks, expected);
    assert!(
        mem_growth < 8192,
        "peak memory grew by {mem_growth} KiB on 32 MiB stream"
    );
    assert_eq!(
        fds_after, fds_before,
        "spill file descriptor leaked: before={fds_before} after={fds_after}"
    );
}

#[cfg(unix)]
#[test]
fn gap_attack_read_peaks_fails_when_tmpdir_unwritable_above_1mib() {
    use std::os::unix::fs::PermissionsExt as _;

    const CHILD: &str = "CLIPNIC_GAP_PEAKS_RO_TMPDIR_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let ro = tmp.path().join("readonly-tmp");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gap_attack_waveform::gap_attack_read_peaks_fails_when_tmpdir_unwritable_above_1mib",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("TMPDIR", &ro)
            .output()
            .unwrap();
        let _ = std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700));
        assert!(
            output.status.success(),
            "child failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    // 1 MiB + 4 bytes (just over 32s of 8 kHz f32le audio) triggers TMPDIR spill.
    let bytes = vec![0_u8; 1024 * 1024 + 4];
    let result = read_peaks(bytes.as_slice(), 96, true);
    assert!(
        result.is_ok(),
        "read_peaks failed on >1 MiB audio stream when TMPDIR is read-only: {result:?}"
    );
}
