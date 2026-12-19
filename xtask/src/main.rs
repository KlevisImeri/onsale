use klevis_xtask::{Config, DockerConfig};

fn main() -> anyhow::Result<()> {
    Config::new()
        .cargo_features(["server"])
        .pre_check(
            "cargo",
            [
                "check",
                "--target",
                "wasm32-unknown-unknown",
                "--features",
                "web",
            ],
        )
        .docker(
            DockerConfig::new()
                .remote("sshkos0", "onsale")
                .remote_dirs(["data"])
                .remote_health_url("http://127.0.0.1:8084/api/health"),
        )
        .run()
}
