use crate::{
    providers::pastebin::{
        constants::URL,
        parsers::{FromHtml as _, user::User},
    },
    state::AppState,
    web::{
        error::{self, Error, render_error},
        render::{create_html_response, safe_render_template},
    },
};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing,
};

pub fn get_router(state: AppState) -> Router {
    Router::new()
        .route("/{username}", routing::get(user))
        .route("/json/{username}", routing::get(json_user))
        .with_state(state)
}

async fn user(State(state): State<AppState>, Path(username): Path<String>) -> impl IntoResponse {
    let dom = state.client.get_html(&format!("{URL}/u/{username}")).await;
    match dom {
        Ok(dom) => {
            let user = match User::from_html(&dom) {
                Ok(u) => u,
                Err(e) => {
                    return render_error(Error::new(
                        500,
                        format!("Failed to parse user page: {}", e),
                        error::ErrorSource::Internal,
                    ));
                }
            };
            match safe_render_template("pastebin/user.html", &user) {
                Ok(rendered) => match create_html_response(rendered, 200) {
                    Ok(response) => response,
                    Err(app_err) => render_error(Error::from(app_err)),
                },
                Err(app_err) => render_error(Error::from(app_err)),
            }
        }
        Err(err) => error::construct_error(err),
    }
}

async fn json_user(
    State(state): State<AppState>,
    Path(username): Path<String>,
) -> Result<Json<User>, Response<Body>> {
    let dom = state
        .client
        .get_html(&format!("{URL}/u/{username}"))
        .await
        .map_err(error::construct_error)?;

    let user = User::from_html(&dom).map_err(|e| {
        error::render_error(error::Error::new(
            500,
            format!("Failed to parse user page: {}", e),
            error::ErrorSource::Internal,
        ))
    })?;
    Ok(Json(user))
}
