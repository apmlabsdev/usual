//! Keeps `n` threads busy for `s` seconds: `burn <threads> <seconds>`. For tests.
fn main() {
    let a: Vec<u64> = std::env::args().skip(1).map(|x| x.parse().unwrap()).collect();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(a[1]);
    let work = move || while std::time::Instant::now() < end { std::hint::black_box(0); };
    let t: Vec<_> = (0..a[0]).map(|_| std::thread::spawn(work)).collect();
    t.into_iter().for_each(|t| t.join().unwrap());
}
