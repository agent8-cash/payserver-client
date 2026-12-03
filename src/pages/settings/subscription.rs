//! Subscribing to a plan, from the account settings.
//!
//! Until this existed `POST /users/me/signup` was reachable only by hand with
//! `curl`, so a merchant who wanted to subscribe could not. The flow is two
//! calls: list the plans, then enrol on the chosen one and follow the checkout
//! link the server hands back.
//!
//! Most self-hosted servers run no signup service at all. That is the ordinary
//! case, not a fault: both endpoints answer `404`, and this card then renders
//! nothing whatsoever rather than showing a merchant a flow their server
//! cannot complete.

use leptos::prelude::*;

use crate::api::{ApiClient, ApiError, SignupPlan, SignupStarted};

/// What the plan list means for what to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PlansView {
    /// This server has no signup service: draw nothing at all.
    Hidden,
    /// Plans to choose from.
    Offered(Vec<SignupPlan>),
    /// Signup is configured, but nothing is on offer. Said plainly, because a
    /// picker with no options is indistinguishable from a broken one.
    NoneOffered,
    /// The list could not be read, which is worth saying out loud.
    Failed(String),
}

/// Read the plan list into a decision about what to render.
///
/// A `404` is the "no signup service here" answer and is the one error that
/// hides the card instead of reporting itself.
pub(super) fn plans_view(result: &Result<Vec<SignupPlan>, ApiError>) -> PlansView {
    match result {
        Ok(plans) if plans.is_empty() => PlansView::NoneOffered,
        Ok(plans) => PlansView::Offered(plans.clone()),
        Err(ApiError::Http { status: 404, .. }) => PlansView::Hidden,
        Err(ApiError::Network(_)) => PlansView::Failed(NETWORK_MESSAGE.to_string()),
        Err(_) => PlansView::Failed("The plans on offer could not be loaded.".to_string()),
    }
}

/// What came back from asking to subscribe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SignupOutcome {
    /// Subscribed; send the browser here to pay. Only ever an `https` URL.
    Redirect(String),
    /// Subscribed, with nothing to pay - so there is no link to follow.
    Enrolled,
    /// The account already has a subscription.
    AlreadySubscribed,
    /// No such plan, or signup is not configured on this server.
    NotConfigured,
    /// Anything else, said in one sentence that does not promise a retry.
    Failed(String),
}

/// Said for a failure the merchant can do something about by trying again.
const NETWORK_MESSAGE: &str = "Could not reach the server. Check your connection and try again.";

/// Read a signup result into the one thing that happens next.
///
/// A `checkout_url` is only followed when it is `https`. The server already
/// withholds anything else, so this is the second of two checks rather than
/// the only one - and the one that is in the same binary as the navigation it
/// guards.
pub(super) fn signup_outcome(result: Result<SignupStarted, ApiError>) -> SignupOutcome {
    match result {
        Ok(SignupStarted { checkout_url }) => match checkout_url {
            Some(url) if url.starts_with("https://") => SignupOutcome::Redirect(url),
            // Enrolled either way: an absent link means nothing is owed, and a
            // link we refuse to follow must not look like a failure to enrol.
            _ => SignupOutcome::Enrolled,
        },
        Err(ApiError::Http { status: 409, .. }) => SignupOutcome::AlreadySubscribed,
        Err(ApiError::Http { status: 404, .. }) => SignupOutcome::NotConfigured,
        Err(ApiError::Network(_)) => SignupOutcome::Failed(NETWORK_MESSAGE.to_string()),
        Err(ApiError::Http { .. }) => {
            SignupOutcome::Failed("Signup is unavailable right now. Try again later.".to_string())
        }
        Err(ApiError::Parse(_)) => {
            SignupOutcome::Failed("The server's answer could not be read.".to_string())
        }
        // The client has already told the shell the session is over; this is
        // only what the card says in the moment before that takes effect.
        Err(ApiError::Unauthorized) => {
            SignupOutcome::Failed("Your session has ended. Sign in again to subscribe.".to_string())
        }
    }
}

/// The sentence shown for each outcome, and whether it reads as a failure.
///
/// `current_plan` is the plan name from the account's own standing, so the
/// "already subscribed" answer can name what the account is actually on
/// instead of only refusing.
pub(super) fn outcome_message(
    outcome: &SignupOutcome,
    current_plan: Option<&str>,
) -> (String, bool) {
    match outcome {
        // Navigation is already under way; this is what shows behind it if the
        // browser is slow to leave.
        SignupOutcome::Redirect(_) => ("Taking you to the checkout...".to_string(), false),
        SignupOutcome::Enrolled => (
            "You are subscribed. There is nothing to pay.".to_string(),
            false,
        ),
        SignupOutcome::AlreadySubscribed => (
            match current_plan {
                Some(name) => format!("This account is already subscribed, on {name}."),
                None => "This account already has a subscription.".to_string(),
            },
            true,
        ),
        SignupOutcome::NotConfigured => (
            "Signup is not available on this server, so there is nothing to subscribe to here."
                .to_string(),
            true,
        ),
        SignupOutcome::Failed(message) => (message.clone(), true),
    }
}

/// Send the browser to the checkout. Separate so the decision above stays
/// testable off a wasm host, where navigating is not possible at all.
fn navigate_to(url: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.location().set_href(url);
    }
}

/// Pick a plan and subscribe to it.
///
/// Renders nothing on a server with no signup service - see the module note.
#[component]
pub fn SubscriptionCard() -> impl IntoView {
    let api = use_context::<Signal<ApiClient>>().expect("ApiClient must be provided");

    let plans = LocalResource::new(move || {
        let api = api.get();
        async move { api.list_signup_plans().await }
    });

    // Only ever read to name the plan an already-subscribed account is on, so
    // a failure here costs the wording of one message and nothing else.
    let standing = LocalResource::new(move || {
        let api = api.get();
        async move { api.get_account_standing().await }
    });
    let current_plan = move || {
        standing
            .get()
            .and_then(|s| (*s).as_ref().ok().and_then(|s| s.plan_name.clone()))
    };

    // The plan the picker is on. `None` until the list arrives, then the first
    // plan offered - so Subscribe is never armed without a chosen plan.
    let (chosen, set_chosen) = signal(Option::<i64>::None);
    // Armed from an effect rather than from the view: writing a signal while
    // rendering the markup that reads it is how a render loop starts.
    Effect::new(move |_| {
        if let Some(result) = plans.get()
            && let Ok(offered) = &*result
            && chosen.get_untracked().is_none()
            && let Some(first) = offered.first()
        {
            set_chosen.set(Some(first.id));
        }
    });
    let (busy, set_busy) = signal(false);
    let (outcome, set_outcome) = signal(Option::<SignupOutcome>::None);

    let on_submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(plan_id) = chosen.get() else {
            return;
        };
        if busy.get() {
            return;
        }
        let api = api.get();
        set_busy.set(true);
        set_outcome.set(None);
        leptos::task::spawn_local(async move {
            let decided = signup_outcome(api.signup_for_plan(plan_id).await);
            // Set before navigating: the outcome is what shows if the browser
            // takes its time leaving the page.
            let _ = set_outcome.try_set(Some(decided.clone()));
            // Cleared on every path, including the redirect: a button left
            // spinning on a page that never leaves is the one failure a
            // merchant cannot tell apart from the request still being in
            // flight.
            let _ = set_busy.try_set(false);
            if let SignupOutcome::Redirect(url) = decided {
                navigate_to(&url);
            }
        });
    };

    view! {
        {move || {
            let Some(result) = plans.get() else {
                // Nothing is drawn while the list is in flight: on most servers
                // the answer is "no signup service", and a card that appears
                // and then vanishes is worse than one that never appeared.
                return ().into_any();
            };
            match plans_view(&*result) {
                PlansView::Hidden => ().into_any(),
                PlansView::Failed(message) => view! {
                    <div class="ps-card">
                        <div class="ps-card-header">
                            <h3>"Subscription"</h3>
                        </div>
                        <div class="ps-card-body">
                            <p class="text-error">{message}</p>
                        </div>
                    </div>
                }
                .into_any(),
                PlansView::NoneOffered => view! {
                    <div class="ps-card">
                        <div class="ps-card-header">
                            <h3>"Subscription"</h3>
                        </div>
                        <div class="ps-card-body">
                            <p class="text-muted">
                                "No plans are on offer on this server."
                            </p>
                        </div>
                    </div>
                }
                .into_any(),
                PlansView::Offered(offered) => {
                    let options = offered
                        .iter()
                        .map(|plan| {
                            let label = match &plan.description {
                                Some(description) => {
                                    format!("{} - {}", plan.name, description)
                                }
                                None => plan.name.clone(),
                            };
                            let id = plan.id;
                            view! {
                                <option value=id.to_string() selected=move || chosen.get() == Some(id)>
                                    {label}
                                </option>
                            }
                        })
                        .collect_view();
                    view! {
                        <div class="ps-card">
                            <div class="ps-card-header">
                                <h3>"Subscription"</h3>
                                <span class="badge badge-neutral">"Plan"</span>
                            </div>
                            <div class="ps-card-body">
                                <p class="form-help" style="margin-bottom: 16px;">
                                    "Choose a plan to subscribe to. You will be taken to a checkout page to pay."
                                </p>
                                <form on:submit=on_submit>
                                    <div class="form-group">
                                        <label class="form-label" for="signup-plan">"Plan"</label>
                                        <select
                                            id="signup-plan"
                                            class="form-input form-select"
                                            on:change=move |ev| {
                                                set_chosen.set(event_target_value(&ev).parse::<i64>().ok());
                                            }
                                        >
                                            {options}
                                        </select>
                                    </div>
                                    <div class="form-actions">
                                        <button
                                            class="ps-btn ps-btn-primary ps-btn-sm"
                                            type="submit"
                                            disabled=move || busy.get() || chosen.get().is_none()
                                        >
                                            {move || if busy.get() { "Subscribing..." } else { "Subscribe" }}
                                        </button>
                                    </div>
                                </form>
                                {move || outcome.get().map(|o| {
                                    let (message, is_failure) = outcome_message(&o, current_plan().as_deref());
                                    let class = if is_failure { "text-error" } else { "form-help" };
                                    view! { <p role="status" class=class>{message}</p> }
                                })}
                            </div>
                        </div>
                    }
                    .into_any()
                }
            }
        }}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a test transport answers a signup POST with. A plain `fn` pointer,
    /// which every reply below is.
    type Reply = fn(serde_json::Value) -> Result<serde_json::Value, ApiError>;

    /// Decide an outcome the way the card does, driving the real client method
    /// through its own transport seam rather than hand-building an `ApiError`:
    /// the route, the request body and the decision are covered together.
    fn outcome_for(reply: Reply) -> SignupOutcome {
        let client = ApiClient::with_test_transport(
            "",
            std::sync::Arc::new(move |spec| {
                assert_eq!(spec.method, "POST");
                assert_eq!(spec.path, "/api/users/me/signup");
                reply(spec.body.clone().unwrap_or(serde_json::Value::Null))
            }),
        );
        let fut = client.signup_for_plan(7);
        let mut fut = std::pin::pin!(fut);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(value) = fut.as_mut().poll(&mut cx) {
                return signup_outcome(value);
            }
        }
    }

    fn plan(id: i64, description: Option<&str>) -> SignupPlan {
        SignupPlan {
            id,
            name: format!("Plan {id}"),
            description: description.map(str::to_string),
        }
    }

    // ---- the plan list decides whether anything is drawn at all ----

    #[test]
    fn no_signup_service_draws_nothing() {
        let got = plans_view(&Err(ApiError::Http {
            status: 404,
            message: "signup is not available".to_string(),
        }));
        assert_eq!(got, PlansView::Hidden);
    }

    #[test]
    fn plans_on_offer_are_offered() {
        let plans = vec![plan(1, Some("A description.")), plan(2, None)];
        assert_eq!(plans_view(&Ok(plans.clone())), PlansView::Offered(plans));
    }

    #[test]
    fn signup_configured_with_no_plans_says_so_rather_than_drawing_an_empty_picker() {
        assert_eq!(plans_view(&Ok(vec![])), PlansView::NoneOffered);
    }

    #[test]
    fn a_list_that_could_not_be_read_is_reported_not_hidden() {
        let got = plans_view(&Err(ApiError::Network("dns".to_string())));
        assert_eq!(got, PlansView::Failed(NETWORK_MESSAGE.to_string()));
        // Specifically not Hidden: only a 404 hides the card.
        assert_ne!(
            plans_view(&Err(ApiError::Http {
                status: 500,
                message: String::new()
            })),
            PlansView::Hidden
        );
    }

    // ---- the three answers a merchant has to be told apart ----

    #[test]
    fn a_409_reports_the_existing_subscription_and_names_the_current_plan() {
        let got = outcome_for(|_| {
            Err(ApiError::Http {
                status: 409,
                message: "this account already has a subscription".to_string(),
            })
        });
        assert_eq!(got, SignupOutcome::AlreadySubscribed);
        let (named, failure) = outcome_message(&got, Some("Standard"));
        assert!(failure);
        assert!(named.contains("Standard"), "{named}");
        // With no standing to read, it still says what happened.
        let (unnamed, _) = outcome_message(&got, None);
        assert!(unnamed.contains("already has a subscription"), "{unnamed}");
    }

    #[test]
    fn a_404_says_signup_is_not_configured_instead_of_spinning() {
        let got = outcome_for(|_| {
            Err(ApiError::Http {
                status: 404,
                message: "no such plan".to_string(),
            })
        });
        assert_eq!(got, SignupOutcome::NotConfigured);
        let (message, failure) = outcome_message(&got, None);
        assert!(failure);
        assert!(message.contains("not available"), "{message}");
    }

    #[test]
    fn a_network_error_is_visible_and_invites_a_retry() {
        let got = outcome_for(|_| Err(ApiError::Network("connection refused".to_string())));
        let (message, failure) = outcome_message(&got, None);
        assert!(failure);
        assert_eq!(message, NETWORK_MESSAGE);
    }

    // ---- and the success paths ----

    #[test]
    fn a_201_with_a_link_redirects_to_it() {
        let got = outcome_for(|body| {
            assert_eq!(body, serde_json::json!({ "plan_id": 7 }));
            Ok(serde_json::json!({ "checkout_url": "https://pay.example/c" }))
        });
        assert_eq!(
            got,
            SignupOutcome::Redirect("https://pay.example/c".to_string())
        );
    }

    #[test]
    fn a_201_with_nothing_to_pay_reads_as_subscribed() {
        let got = outcome_for(|_| Ok(serde_json::json!({ "checkout_url": null })));
        assert_eq!(got, SignupOutcome::Enrolled);
        let (message, failure) = outcome_message(&got, None);
        assert!(!failure, "{message}");
        assert!(message.contains("subscribed"), "{message}");
    }

    #[test]
    fn a_link_that_is_not_https_is_never_navigated_to() {
        // The account is enrolled either way, so each of these is a success
        // with no link to follow - never a redirect, and never a failure.
        for url in [
            "javascript:alert(1)",
            "http://pay.example/c",
            "//pay.example/c",
        ] {
            let started = SignupStarted {
                checkout_url: Some(url.to_string()),
            };
            assert_eq!(
                signup_outcome(Ok(started)),
                SignupOutcome::Enrolled,
                "{url}"
            );
        }
    }

    #[test]
    fn an_unexpected_status_does_not_claim_a_subscription() {
        let got = outcome_for(|_| {
            Err(ApiError::Http {
                status: 502,
                message: "signup is unavailable; try again later".to_string(),
            })
        });
        let (message, failure) = outcome_message(&got, None);
        assert!(failure);
        assert!(message.contains("unavailable"), "{message}");
        assert_ne!(got, SignupOutcome::Enrolled);
    }
}
