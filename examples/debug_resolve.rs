#![allow(clippy::unwrap_used)]

use std::env;
use stream_prism::provider::ProviderRegistry;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Enable tracing logs
    tracing_subscriber::fmt::init();

    // Get URL from command line
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: cargo run --example debug_resolve -- <TARGET_URL>");
        eprintln!("Example: cargo run --example debug_resolve -- \"https://www.youtube.com/watch?v=dngiI-xU5Z8\"");
        std::process::exit(1);
    }
    let target_url = &args[1];

    println!("Initializing ProviderRegistry...");
    let mut registry = ProviderRegistry::new();
    let providers_dir = env::var("PROVIDERS_DIR").unwrap_or_else(|_| "./providers".to_string());
    registry.load_from_dir(&providers_dir)?;

    println!("\n--- Phase 1: Finding matched provider ---");
    if let Some(provider) = registry.find_provider(target_url) {
        println!("Matched Provider ID: {}", provider.id);
        println!(
            "Endpoint Host: {}",
            stream_prism::model::http_url_host(&provider.endpoint).unwrap_or_default()
        );
        println!("Priority: {}", provider.priority);
        println!("URL Patterns: {:?}", provider.capabilities.url_patterns);
    } else {
        eprintln!(
            "Error: No provider registered in '{}' matches the target URL",
            providers_dir
        );
        std::process::exit(1);
    }

    println!("\n--- Phase 2: Running fetch_feed ---");
    match registry.fetch_feed(target_url).await {
        Ok(feed) => {
            println!("Successfully fetched feed!");
            println!("Feed ID: {}", feed.id);
            println!("Feed Title: {}", feed.title);
            println!("Feed Author: {:?}", feed.author);
            println!("Feed Cover: {:?}", feed.cover_url);
            println!("Total Episodes/Items: {}", feed.items.len());
            if let Some(first) = feed.items.first() {
                println!(
                    "First Episode: {} (ID: {}, Duration: {:?}s)",
                    first.title, first.id, first.duration
                );
            }
        }
        Err(_) => eprintln!("Fetch Feed Failed (details omitted to protect source URLs)"),
    }

    println!("\n--- Phase 3: Running resolve_stream ---");
    match registry.resolve_stream(target_url).await {
        Ok(target) => {
            println!("Successfully resolved playback target!");
            println!(
                "Playback Host: {}",
                stream_prism::model::http_url_host(&target.url).unwrap_or_default()
            );
            println!("Content Type: {:?}", target.content_type);
            println!("Expires At: {:?}", target.expires_at);
        }
        Err(_) => eprintln!("Resolve Stream Failed (details omitted to protect source URLs)"),
    }

    Ok(())
}
