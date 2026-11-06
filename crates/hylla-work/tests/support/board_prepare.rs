//! Run-owned preparation outside the consumer's per-test deadline.
mod big_board;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    assert_eq!(
        args.len(),
        3,
        "board-prepare <run-dir> <base,tenfold> <seconds>"
    );
    let deadline = big_board::PreparationDeadline::new(args[2].parse().expect("finite seconds"));
    let mut seen = std::collections::BTreeSet::new();
    for name in args[1].split(',') {
        assert!(seen.insert(name), "scale requested twice: {name}");
        let scale = match name {
            "base" => big_board::Scale::Base,
            "tenfold" => big_board::Scale::Tenfold,
            _ => panic!("unsupported scale {name}"),
        };
        let seed = big_board::PreparedBoard::prepare(scale, &deadline).await;
        seed.publish(std::path::Path::new(&args[0]), scale, &deadline);
        deadline.phase(&format!("published {name}"));
    }
    deadline.phase("all requested scales ready");
}
