use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config_path = std::env::var("MEDMESH_CONFIG_PATH").map(PathBuf::from).ok();
    let config = medmesh_config::resolve(config_path.as_deref())?;
    let node = medmesh_node::bootstrap(&config).await?;
    node.join().await
}
