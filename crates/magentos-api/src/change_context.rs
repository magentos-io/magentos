//! Attributes every mutation of a request in the change log.

use axum::{
    extract::Request,
    middleware::Next,
    response::{IntoResponse, Response},
};
use magentos_storage::{ChangeContext, with_change_context};

use crate::actor::Actor;

const REQUEST_ID_HEADER: &str = "x-request-id";
const MAX_REQUEST_ID_LENGTH: usize = 128;

/// Runs a request inside its change context, so that no handler can forget to
/// pass the actor along. A malformed actor rejects the request here.
pub(crate) async fn attribute_changes(
    Actor(actor): Actor,
    request: Request,
    next: Next,
) -> Response {
    // Clients may supply this header, so it is only a correlation label.
    let request_id = request
        .headers()
        .get(REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= MAX_REQUEST_ID_LENGTH)
        .map(str::to_owned);
    let context = ChangeContext { actor, request_id };
    with_change_context(context, next.run(request))
        .await
        .into_response()
}
