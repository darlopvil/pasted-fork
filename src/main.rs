use std::env;
use tokio::net::TcpListener;

mod client;
mod providers;
mod state;
mod templates;
mod web;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::var("PORT").unwrap_or("3000".to_string());
    let host = env::var("HOST").unwrap_or("0.0.0.0".to_string());
    let addr = format!("{}:{}", host, port);

    web::info::DEPLOY_DATE.get_or_init(|| chrono::Local::now().to_rfc2822());

    let db = match state::open_db() {
        Ok(db) => db,
        Err(e) => {
            eprintln!("Failed to open the cache database: {}", e);
            return Err(e.into());
        }
    };

    let app = match web::router(db) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("Failed to initialize application state: {}", e);
            return Err(e);
        }
    };

    let listener = match TcpListener::bind(&addr).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("Failed to bind to address {}: {}", addr, e);
            return Err(e.into());
        }
    };

    println!("Listening at {}", addr);

    if let Err(e) = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            match tokio::signal::ctrl_c().await {
                Ok(_) => println!("Received shutdown signal"),
                Err(e) => eprintln!("Failed to install CTRL+C signal handler: {}", e),
            }
        })
        .await
    {
        eprintln!("Server error: {}", e);
        return Err(e.into());
    }

    println!("Shutting down");
    Ok(())
}
