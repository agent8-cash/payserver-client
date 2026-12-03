//! Choosing a plan: list what is on offer, and enrol on one.
//!
//! Both calls are the signed-in merchant's own: the account is the session's,
//! and there is no field in either request to name another one. A `404` from
//! either is the ordinary answer on a server with no signup service
//! configured - most self-hosted ones - and not an error to report as a fault.

use serde::Serialize;

use super::{ApiClient, ApiError};
use crate::api::{PlanList, SignupPlan, SignupStarted};

/// The body of `POST /users/me/signup`.
///
/// The server declares this `deny_unknown_fields`, so it is a named struct
/// rather than an ad-hoc JSON object: an extra field here would be a 422 at
/// runtime, and this way it cannot compile.
#[derive(Debug, Serialize)]
struct SignupRequest {
    plan_id: i64,
}

impl ApiClient {
    /// The plans the signed-in merchant may choose from.
    ///
    /// `Err(Http { status: 404, .. })` means this server has no signup service
    /// - the caller hides the whole flow rather than reporting a failure.
    pub async fn list_signup_plans(&self) -> Result<Vec<SignupPlan>, ApiError> {
        let list: PlanList = self.get("/api/users/me/plans").await?;
        Ok(list.plans)
    }

    /// Enrol the signed-in merchant on `plan_id` and return where to pay.
    ///
    /// A POST because it enrols the caller and creates an invoice, which is
    /// also why no link anywhere navigates to it.
    pub async fn signup_for_plan(&self, plan_id: i64) -> Result<SignupStarted, ApiError> {
        self.post("/api/users/me/signup", &SignupRequest { plan_id })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a test transport answers with. A plain `fn` pointer, which every
    /// reply below is, since none of them captures anything.
    type Reply = fn(super::super::RequestSpec) -> Result<serde_json::Value, ApiError>;

    /// The transport seam is synchronous, so a future built on it is always
    /// ready on the first poll; same helper as the `standing` tests use.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(value) = fut.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    /// A client whose transport answers with `reply`, so the method under test
    /// - the request it builds included - runs for real under `cargo test`.
    fn answering(reply: Reply) -> ApiClient {
        ApiClient::with_test_transport("", std::sync::Arc::new(reply))
    }

    #[test]
    fn plans_are_read_from_the_merchants_own_endpoint() {
        let client = answering(|spec| {
            assert_eq!(spec.method, "GET");
            assert_eq!(spec.path, "/api/users/me/plans");
            assert_eq!(spec.body, None);
            Ok(serde_json::json!({
                "plans": [
                    { "id": 1, "name": "Standard", "description": "A description." },
                    { "id": 2, "name": "Extended" },
                ]
            }))
        });
        let plans = block_on(client.list_signup_plans()).expect("the list is readable");
        assert_eq!(plans.len(), 2);
        assert_eq!(plans[0].id, 1);
        assert_eq!(plans[1].description, None);
    }

    #[test]
    fn signing_up_posts_the_chosen_plan_and_nothing_else() {
        let client = answering(|spec| {
            assert_eq!(spec.method, "POST");
            assert_eq!(spec.path, "/api/users/me/signup");
            // Exactly one field: the server refuses unknown ones.
            assert_eq!(spec.body, Some(serde_json::json!({ "plan_id": 42 })));
            Ok(serde_json::json!({ "checkout_url": "https://pay.example/c" }))
        });
        let started = block_on(client.signup_for_plan(42)).expect("a 201 is readable");
        assert_eq!(
            started.checkout_url.as_deref(),
            Some("https://pay.example/c")
        );
    }

    #[test]
    fn a_signup_with_nothing_to_pay_is_not_an_error() {
        let client = answering(|_| Ok(serde_json::json!({ "checkout_url": null })));
        let started = block_on(client.signup_for_plan(1)).expect("an absent link is still a 201");
        assert_eq!(started.checkout_url, None);
    }

    #[test]
    fn the_statuses_the_caller_distinguishes_arrive_as_typed_errors() {
        for status in [404u16, 409, 502] {
            let client = ApiClient::with_test_transport(
                "",
                std::sync::Arc::new(move |_| {
                    Err(ApiError::Http {
                        status,
                        message: "refused".to_string(),
                    })
                }),
            );
            match block_on(client.signup_for_plan(1)) {
                Err(ApiError::Http { status: got, .. }) => assert_eq!(got, status),
                other => panic!("expected an HTTP {status}, got {other:?}"),
            }
        }
    }
}
