use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tracing::{info, Level};
use tracing_subscriber::FmtSubscriber;

use stream_prism::deployment::{load_deployment, ProcessEnvironment};
use stream_prism::routes;
use stream_prism::runtime::ProductionApiService;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let subscriber = FmtSubscriber::builder()
        .with_max_level(Level::INFO)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .json()
        .finish();
    tracing::subscriber::set_global_default(subscriber)?;

    match command(std::env::args().skip(1))? {
        Command::Validate { config } => {
            validated_startup(&config).await?;
            info!("deployment validation succeeded");
            Ok(())
        }
        Command::Serve { config } => {
            let service = validated_startup(&config).await?;
            let app = routes::app(service);
            let host = std::env::var("WEB_HOST").unwrap_or_else(|_| "0.0.0.0".to_owned());
            let port = std::env::var("WEB_PORT").unwrap_or_else(|_| "8080".to_owned());
            let address = format!("{host}:{port}");
            let listener = tokio::net::TcpListener::bind(&address).await?;
            info!(bind_address = %address, "StreamPrism Core is ready");
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown_signal())
                .await?;
            Ok(())
        }
    }
}

async fn validated_startup(
    config: &Path,
) -> Result<Arc<ProductionApiService>, Box<dyn std::error::Error>> {
    let deployment = Arc::new(load_deployment(config, &ProcessEnvironment)?);
    let ready = deployment.validate_startup().await?;
    Ok(ProductionApiService::from_ready(ready)?)
}

#[allow(clippy::expect_used)]
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    info!("shutdown signal received; gracefully stopping");
}

#[derive(Debug, Eq, PartialEq)]
enum Command {
    Validate { config: PathBuf },
    Serve { config: PathBuf },
}

fn command(arguments: impl IntoIterator<Item = String>) -> Result<Command, io::Error> {
    let mut arguments = arguments.into_iter();
    let first = arguments.next();
    let validate = first.as_deref() == Some("validate");
    let mut current = if validate { arguments.next() } else { first };
    let mut config = None;
    while let Some(argument) = current {
        if argument != "--config" || config.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "usage: stream-prism [validate] --config <path>",
            ));
        }
        config = Some(PathBuf::from(arguments.next().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "--config requires a path")
        })?));
        current = arguments.next();
    }
    let config = match config {
        Some(config) => config,
        None if !validate => std::env::var_os("STREAM_PRISM_CONFIG")
            .map(PathBuf::from)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--config or STREAM_PRISM_CONFIG is required",
                )
            })?,
        None => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "validate requires --config <path>",
            ));
        }
    };
    Ok(if validate {
        Command::Validate { config }
    } else {
        Command::Serve { config }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_validate_and_server_config_selection() {
        assert_eq!(
            command(["validate".into(), "--config".into(), "v2.yaml".into()]).unwrap(),
            Command::Validate {
                config: PathBuf::from("v2.yaml")
            }
        );
        assert_eq!(
            command(["--config".into(), "v2.yaml".into()]).unwrap(),
            Command::Serve {
                config: PathBuf::from("v2.yaml")
            }
        );
    }

    #[test]
    fn rejects_legacy_or_ambiguous_arguments() {
        for arguments in [
            vec!["--providers-dir".into(), "providers".into()],
            vec!["validate".into()],
            vec!["--config".into()],
            vec!["--config".into(), "a".into(), "--config".into(), "b".into()],
        ] {
            assert!(command(arguments).is_err());
        }
    }
}
