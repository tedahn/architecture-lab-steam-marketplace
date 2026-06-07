set shell := ["bash", "-uc"]

# run the live server (dashboard :8080, order gateway tcp :9001)
serve:
    cargo run --release -p server

# flood the gateway with synthetic orders
load addr="127.0.0.1:9001":
    cargo run --release -p load-gen -- {{addr}}

# bring the whole demo up in docker (server + loadgen)
demo:
    docker compose up --build

# kill -9 failover demo: primary dies mid-flood, standby promotes with zero loss
demo-failover n="50000":
    cargo run --release -p replication --bin failover-demo -- {{n}}

# matching-engine throughput benchmark
bench:
    cargo bench -p engine-core

# full test suite
test:
    cargo test --all

# fmt + clippy gate
check:
    cargo fmt --all -- --check
    cargo clippy --all-targets -- -D warnings
