use criterion::{criterion_group, criterion_main, BatchSize, Criterion, Throughput};
use engine_core::{Engine, FeeConfig};
use protocol::{Command, SeqCommand, Side};

fn genesis() -> Vec<SeqCommand> {
    vec![
        SeqCommand {
            seq: 1,
            ts: 0,
            command: Command::Deposit {
                user_id: 1,
                amount: i64::MAX / 4,
            },
        },
        SeqCommand {
            seq: 2,
            ts: 0,
            command: Command::MintItems {
                user_id: 2,
                market: "m".into(),
                quantity: u64::MAX / 4,
            },
        },
    ]
}

/// Alternating sell@100 / buy@100 — each buy fully consumes the resting sell,
/// so the book stays bounded and every other order produces a trade.
fn order_stream(n: u64) -> Vec<SeqCommand> {
    let mut v = Vec::with_capacity(n as usize);
    let mut seq = 3u64;
    for i in 0..n {
        let (user, side) = if i % 2 == 0 {
            (2, Side::Sell)
        } else {
            (1, Side::Buy)
        };
        v.push(SeqCommand {
            seq,
            ts: seq as i64,
            command: Command::PlaceOrder {
                client_order_id: format!("o{seq}"),
                user_id: user,
                market: "m".into(),
                side,
                limit_price: 100,
                quantity: 1,
            },
        });
        seq += 1;
    }
    v
}

fn bench_matching(c: &mut Criterion) {
    let n = 10_000u64;
    let gen = genesis();
    let stream = order_stream(n);

    let mut group = c.benchmark_group("engine");
    group.throughput(Throughput::Elements(n));
    group.bench_function("apply_10k_orders", |b| {
        b.iter_batched(
            || {
                let mut e = Engine::new(FeeConfig::default(), 0);
                for g in &gen {
                    e.apply(g.clone());
                }
                (e, stream.clone())
            },
            |(mut e, stream)| {
                for sc in stream {
                    e.apply(sc);
                }
            },
            BatchSize::SmallInput,
        )
    });
    group.finish();
}

criterion_group!(benches, bench_matching);
criterion_main!(benches);
