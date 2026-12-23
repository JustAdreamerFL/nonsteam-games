//! Times two back to back whole-system scans with the current walker, so the
//! "0.3 s" the dialog shows can be checked against the real elapsed time.
use nonsteam_core::scan::{self, ScanObserver, ScanOptions, ScanProgress};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

struct Quiet;

impl ScanObserver for Quiet {
    fn progress(&self, _progress: &ScanProgress) {}
}

fn main() {
    for round in 1..=2 {
        let cancel = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let outcome = scan::scan_games(
            &ScanOptions {
                roots: Vec::new(),
                threads: 0,
                min_score: 6.0,
                cancel,
            },
            &Quiet,
        );
        println!(
            "round {round}: wall {:.2} s, walk {:.2} s, filter {:.2} s, dirs {}, files {}, exes {}, games {}, cancelled {}",
            start.elapsed().as_secs_f64(),
            outcome.stats.walk_seconds,
            outcome.stats.filter_seconds,
            outcome.stats.dirs,
            outcome.stats.files,
            outcome.stats.total_exes,
            outcome.games.len(),
            outcome.cancelled,
        );
    }
}
