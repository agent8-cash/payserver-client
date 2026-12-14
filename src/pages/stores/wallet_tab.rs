//! Wallet rotation tab: rotate the xpub a store's payment methods derive
//! from.
//!
//! This is the one wallet operation that previously had no client binding at
//! all - promoting a wallet to primary and pinning a payment method to a
//! different key both already had one. It is also the one the runbook says
//! matters most: key compromise, a stolen device, a personnel change,
//! scheduled rotation. Those are exactly the moments someone is least likely
//! to be in a position to compose the `curl` call by hand.

use leptos::prelude::*;

use crate::api::{ApiClient, ApiError, RotateWalletRequest, RotateWalletResponse};
use crate::util::chain_name;

use super::format_date;

/// Detects a pasted extended *private* key.
///
/// The server refuses this the same way it refuses any other malformed
/// input - a bare 400, on the BIP-32 version byte, with no body - so without
/// this check the UI would show the same blank "HTTP error 400: " for a
/// pasted `xprv` as for a typo. This names the specific, more likely mistake.
fn looks_like_a_private_key(xpub: &str) -> bool {
    let trimmed = xpub.trim();
    trimmed.starts_with("xprv") || trimmed.starts_with("tprv")
}

const PRIVATE_KEY_MESSAGE: &str = "That is a private key (xprv), not a public one. Rotation \
     needs an extended PUBLIC key - the private key should never leave the wallet software \
     that holds it.";

/// Turns a failed rotation into the message shown to the operator.
///
/// The server's own message wins whenever it sent one - a real diagnosis
/// beats a guess, even when the input also looks like an xprv, since a
/// specific version-byte message from the server is more informative than
/// the canned text below. The private-key guess exists only for the common
/// case where the server's 400 body is empty, since a blank "HTTP error 400:
/// " does not tell anyone pasting an xprv what they got wrong.
fn rotation_error_message(err: &ApiError, xpub: &str) -> String {
    match err {
        ApiError::Http {
            status: 400,
            message,
        } if !message.trim().is_empty() => message.clone(),
        ApiError::Http { status: 400, .. } if looks_like_a_private_key(xpub) => {
            PRIVATE_KEY_MESSAGE.to_string()
        }
        ApiError::Http { status: 400, .. } => {
            "That doesn't look like a valid extended public key, or every \
             payment method already uses it. Check for a typo or a truncated \
             paste - a full xpub is over 100 characters."
                .to_string()
        }
        other => other.to_string(),
    }
}

/// Names of stores (other than `excluding`) whose resolved wallet matches
/// `old_xpub_masked`.
///
/// Compared by masked xpub, not wallet id: the masked value is the only
/// identifier `GET /stores/{id}/wallet` exposes for a store this caller did
/// not just rotate. The mask keeps 8 leading and 8 trailing base58
/// characters, of which the first 4 are the fixed `xpub`/`tpub` prefix, so
/// the random portion is really about 4 leading plus 8 trailing characters.
/// That is still enough that two different wallets sharing one by chance is
/// not a real concern here.
fn stores_sharing_wallet<'a>(
    old_xpub_masked: &str,
    excluding: &str,
    resolved: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
) -> Vec<String> {
    resolved
        .filter(|(store_id, _, masked)| *store_id != excluding && *masked == old_xpub_masked)
        .map(|(_, name, _)| name.to_string())
        .collect()
}

/// What "Rotate" runs before the confirm step: `(outstanding, other_stores)`.
///
/// A pasted private key is refused first, before any request is built - the
/// server would refuse it too, but only after the key had already left the
/// browser. The caller clears the input on `Err`.
async fn pre_rotation_checks(
    api: &ApiClient,
    store_id: &str,
    xpub: &str,
) -> Result<(Option<i64>, Option<Vec<String>>), &'static str> {
    if looks_like_a_private_key(xpub) {
        return Err(PRIVATE_KEY_MESSAGE);
    }
    // Independent checks - run concurrently rather than one after the other,
    // since this is the mid-compromise flow where every second the operator
    // spends staring at a spinner is a second the old key is still live.
    Ok(futures_util::join!(
        fetch_outstanding_invoice_count(api, store_id),
        fetch_stores_sharing_wallet(api, store_id),
    ))
}

/// The outstanding pending/processing/partially-paid invoice count for `store_id`, or `None`
/// if either count could not be fetched.
///
/// `None` is a distinct state from `Some(0)`: this backs the warning that a
/// rotation does not stop old-address collection, and a fetch that failed
/// must never be shown as "0 outstanding" - that reads as safe to someone
/// rotating because a key just leaked, when it actually means the check
/// never ran.
async fn fetch_outstanding_invoice_count(api: &ApiClient, store_id: &str) -> Option<i64> {
    let mut total = 0i64;
    // The same set the server keeps watching addresses for - independent
    // counts, fetched together rather than one status at a time.
    let fetches = ["pending", "processing", "partially_paid"].map(|status| {
        api.list_invoices(Some(store_id), Some(status), None, None, Some(1), Some(0))
    });
    for page in futures_util::future::join_all(fetches).await {
        total += page.ok()?.total;
    }
    Some(total)
}

/// Other stores still resolving to `store_id`'s current wallet, or `None` if
/// the check could not complete.
///
/// `list_stores` is a single, unpaginated call: the server's `GET /stores`
/// handler queries every store the caller owns or belongs to with no
/// `LIMIT`/`OFFSET`, so there is no page this loop could miss.
///
/// Any failed lookup along the way - the store list, or any one candidate
/// store's wallet - aborts with `None` rather than returning a list missing
/// that entry: a rotation made in response to a compromise treats "no other
/// stores" and "couldn't check" as the same green light otherwise, and a
/// silently short list is worse than an explicit "could not verify." A 404
/// on the store's *own* wallet is the one exception - see below - since it
/// answers the question rather than leaving it unknown.
async fn fetch_stores_sharing_wallet(api: &ApiClient, store_id: &str) -> Option<Vec<String>> {
    let current = match api.get_store_wallet(store_id).await {
        Ok(w) => w,
        // No wallet resolves for the store being rotated either - the same
        // ordinary, non-error state handled below for other stores. Nothing
        // can share a wallet that does not exist yet, so this is answered
        // ("no other stores"), not unknown.
        Err(ApiError::Http { status: 404, .. }) => return Some(Vec::new()),
        Err(_) => return None,
    };
    let stores = api.list_stores().await.ok()?;
    let others: Vec<_> = stores
        .iter()
        .filter(|store| store.id.to_string() != store_id)
        .collect();
    let other_ids: Vec<String> = others.iter().map(|store| store.id.to_string()).collect();
    // One other store's wallet does not depend on any other's - fetch them
    // all at once instead of one round trip at a time.
    let fetches = other_ids.iter().map(|id| api.get_store_wallet(id));
    let wallets = futures_util::future::join_all(fetches).await;
    let mut resolved = Vec::with_capacity(others.len());
    for ((store, other_id), wallet) in others.iter().zip(other_ids).zip(wallets) {
        match wallet {
            Ok(other) => resolved.push((other_id, store.name.clone(), other.wallet.xpub_masked)),
            // No wallet resolves for this store at all - a real, ordinary
            // state (see `get_store_wallet`'s own doc), not a fetch failure.
            // It cannot share the key being rotated, so it is excluded
            // rather than collapsing the whole warning to "could not
            // verify" the moment any other store in the account has never
            // had a payment method set up.
            Err(ApiError::Http { status: 404, .. }) => {}
            Err(_) => return None,
        }
    }
    Some(stores_sharing_wallet(
        &current.wallet.xpub_masked,
        store_id,
        resolved
            .iter()
            .map(|(id, name, masked)| (id.as_str(), name.as_str(), masked.as_str())),
    ))
}

/// Whether the "Confirm rotation" button should be disabled.
///
/// `outstanding` and `other_stores` being `None` means "unknown" - a check
/// still loading, or one that failed - not "zero" or "no other stores". Either
/// must block confirmation exactly like an in-flight rotation does, or an
/// operator can click through without ever seeing the warning that failed to
/// load.
fn confirm_rotation_disabled(
    rotating: bool,
    loading_warnings: bool,
    outstanding: &Option<i64>,
    other_stores: &Option<Vec<String>>,
) -> bool {
    rotating || loading_warnings || outstanding.is_none() || other_stores.is_none()
}

/// Whether the xpub input should be locked.
///
/// Locking only on `confirming` left a window open: the checks run (and can
/// take seconds) *before* `confirming` becomes true, so the key being
/// checked could be swapped for a different one - including a pasted private
/// key, bypassing the client-side guard entirely - before the operator ever
/// clicks Confirm. The input must lock the moment the checks start, not once
/// they finish.
fn xpub_input_disabled(confirming: bool, loading_warnings: bool) -> bool {
    confirming || loading_warnings
}

/// The three warnings the confirm step shows before a rotation.
///
/// Prop-only - no context, no resource - so its markup can be rendered and
/// asserted under `cargo test`; `WalletTab` itself cannot be.
#[component]
fn RotationWarnings(
    loading: bool,
    outstanding: Option<i64>,
    other_stores: Option<Vec<String>>,
) -> impl IntoView {
    let count = if loading {
        " Checking how many...".to_string()
    } else {
        match outstanding {
            Some(n) => format!(" Currently outstanding: {n}."),
            None => " Could not check how many - the fetch failed. Check the invoices list \
                     for this store manually before proceeding."
                .to_string(),
        }
    };
    let sharing = (!loading).then(|| match other_stores {
        Some(names) if !names.is_empty() => view! {
            <div class="addresses-info">
                <IconInfo />
                <p>
                    "Rotation is per store, not per account. A wallet can back several \
                     stores, so this moves only this store's payment methods. Still on the \
                     key being replaced: "
                    {names.join(", ")}
                    "."
                </p>
            </div>
        }
        .into_any(),
        Some(_) => ().into_any(),
        None => view! {
            <div class="addresses-info">
                <IconInfo />
                <p style="color: var(--color-error)">
                    "Could not check whether other stores share this wallet - the fetch \
                     failed. Check manually before treating a compromise response as \
                     complete."
                </p>
            </div>
        }
        .into_any(),
    });
    view! {
        <div class="addresses-info">
            <IconInfo />
            <p>
                "In-flight invoices keep collecting on the old key. Pending, processing and \
                 partially paid invoices continue to detect payments on addresses derived \
                 from the old, replaced key after this rotation - that is correct and \
                 expected, not a bug."
                {count}
            </p>
        </div>
        {sharing}
        <div class="addresses-info">
            <IconInfo />
            <p>
                "Derivation indices are not reset. If the account has used this xpub before, \
                 rotation resumes where it left off; a new key starts at index 0."
            </p>
        </div>
    }
}

/// Wallet rotation tab.
#[component]
pub fn WalletTab(store_id: String) -> impl IntoView {
    let api = use_context::<Signal<ApiClient>>().expect("ApiClient must be provided");

    let (refresh, set_refresh) = signal(0u32);
    let sid_fetch = store_id.clone();
    let wallet_resource = LocalResource::new(move || {
        refresh.track();
        let api = api.get();
        let id = sid_fetch.clone();
        async move { api.get_store_wallet(&id).await }
    });

    let (new_xpub, set_new_xpub) = signal(String::new());
    let (reason, set_reason) = signal(String::new());
    let (confirming, set_confirming) = signal(false);
    let (loading_warnings, set_loading_warnings) = signal(false);
    let (outstanding, set_outstanding) = signal(None::<i64>);
    let (other_stores, set_other_stores) = signal(None::<Vec<String>>);
    let (rotating, set_rotating) = signal(false);
    let (rotate_error, set_rotate_error) = signal(None::<String>);
    let (last_rotation, set_last_rotation) = signal(None::<RotateWalletResponse>);

    // Runs the pre-confirmation gate and checks. Shared by the initial
    // "Rotate" click and the retry button below - a transient fetch failure
    // must not be a dead end, since the confirm button stays disabled until
    // both checks report `Some`.
    let sid_checks = store_id.clone();
    let run_warning_checks = move || {
        let xpub = new_xpub.get_untracked().trim().to_string();
        if xpub.is_empty() {
            return;
        }
        set_rotate_error.set(None);
        set_loading_warnings.set(true);
        let api = api.get();
        let sid = sid_checks.clone();
        leptos::task::spawn_local(async move {
            match pre_rotation_checks(&api, &sid, &xpub).await {
                Err(message) => {
                    // Don't leave a private key sitting in the input.
                    let _ = set_new_xpub.try_set(String::new());
                    let _ = set_rotate_error.try_set(Some(message.to_string()));
                    let _ = set_confirming.try_set(false);
                }
                Ok((outstanding_count, sharing)) => {
                    let _ = set_outstanding.try_set(outstanding_count);
                    let _ = set_other_stores.try_set(sharing);
                    let _ = set_confirming.try_set(true);
                }
            }
            let _ = set_loading_warnings.try_set(false);
        });
    };

    let on_start_confirm = {
        let run_warning_checks = run_warning_checks.clone();
        move |_| {
            set_last_rotation.set(None);
            run_warning_checks();
        }
    };

    let on_retry_checks = move |_| {
        run_warning_checks();
    };

    let sid_rotate = store_id.clone();
    let on_confirm_rotate = move |_| {
        let xpub = new_xpub.get_untracked().trim().to_string();
        let reason_value = reason.get_untracked().trim().to_string();
        let api = api.get();
        let sid = sid_rotate.clone();
        set_rotating.set(true);
        set_rotate_error.set(None);
        leptos::task::spawn_local(async move {
            let req = RotateWalletRequest {
                xpub: xpub.clone(),
                reason: (!reason_value.is_empty()).then_some(reason_value),
                // Not a UI gap: a store cannot hold a payment method on any
                // chain family other than eip155 today - the server refuses
                // to create one on a chain with no adapter registered, for
                // every chain family besides EVM, so eip155 is always the
                // whole store. A selector here would offer a namespace that
                // can never have anything to rotate.
                namespace: "eip155".to_string(),
            };
            match api.rotate_store_wallet(&sid, &req).await {
                Ok(response) => {
                    let _ = set_last_rotation.try_set(Some(response));
                    let _ = set_new_xpub.try_set(String::new());
                    let _ = set_reason.try_set(String::new());
                    let _ = set_confirming.try_set(false);
                    let _ = set_refresh.try_update(|c| *c += 1);
                }
                Err(e) => {
                    let message = rotation_error_message(&e, &xpub);
                    let _ = set_rotate_error.try_set(Some(message));
                    // A timed-out rotation may have applied, and its retry then
                    // 400s; reload the current wallet so the page shows which.
                    let _ = set_refresh.try_update(|c| *c += 1);
                }
            }
            let _ = set_rotating.try_set(false);
        });
    };

    view! {
        <div class="store-tab-wallet">
            <Suspense fallback=move || view! { <div class="loading-state">"Loading wallet..."</div> }>
                {move || wallet_resource.get().map(|result| match &*result {
                    Ok(wallet) => {
                        let origin = if wallet.is_override { "Store override" } else { "Account primary" };
                        view! {
                            <div class="ps-card">
                                <div class="ps-card-header"><h3>"Current wallet"</h3></div>
                                <div class="ps-card-body">
                                    <div class="form-group">
                                        <label class="form-label">"Extended Public Key"</label>
                                        <div class="form-static">
                                            <code class="wallet-address-full">{wallet.wallet.xpub_masked.clone()}</code>
                                        </div>
                                    </div>
                                    <div class="form-group">
                                        <label class="form-label">"Derivation Index"</label>
                                        <div class="form-static"><code>{wallet.wallet.derivation_index}</code></div>
                                    </div>
                                    <div class="form-group">
                                        <label class="form-label">"Source"</label>
                                        <div class="form-static">{origin}</div>
                                    </div>
                                </div>
                            </div>
                        }.into_any()
                    }
                    Err(ApiError::Http { status: 404, .. }) => view! {
                        <div class="ps-card">
                            <div class="ps-card-body">
                                <p class="form-help">
                                    "No wallet currently resolves for this store on eip155 - no \
                                     override, and no account primary."
                                </p>
                            </div>
                        </div>
                    }.into_any(),
                    Err(_) => view! {
                        <div class="ps-card">
                            <div class="ps-card-body">
                                <p class="form-help" style="color: var(--color-error)">
                                    "Could not load the current wallet. This is a fetch failure, \
                                     not confirmation that no wallet is configured - reload before \
                                     relying on this page."
                                </p>
                            </div>
                        </div>
                    }.into_any(),
                })}
            </Suspense>

            <div class="ps-card">
                <div class="ps-card-header">
                    <h3>"Rotate wallet key"</h3>
                </div>
                <div class="ps-card-body">
                    <div class="form-group">
                        <label class="form-label">"New extended public key (xpub)"</label>
                        <input
                            type="text"
                            class="form-input"
                            placeholder="xpub..."
                            prop:value=move || new_xpub.get()
                            on:input=move |ev| set_new_xpub.set(event_target_value(&ev))
                            disabled=move || xpub_input_disabled(confirming.get(), loading_warnings.get())
                        />
                        <p class="form-help">
                            "An extended PUBLIC key. The server refuses a private key (xprv) on \
                             its version byte - it never holds one."
                        </p>
                    </div>
                    <div class="form-group">
                        <label class="form-label">"Reason "<span class="text-muted">"(optional)"</span></label>
                        <input
                            type="text"
                            class="form-input"
                            placeholder="key compromise, scheduled rotation, ..."
                            prop:value=move || reason.get()
                            on:input=move |ev| set_reason.set(event_target_value(&ev))
                            disabled=move || confirming.get()
                        />
                    </div>

                    {move || rotate_error.get().map(|msg| view! {
                        <p style="color: var(--color-error)">{msg}</p>
                    })}

                    {move || (!confirming.get()).then(|| {
                        let on_start_confirm = on_start_confirm.clone();
                        view! {
                        <div class="form-actions">
                            <button
                                class="ps-btn ps-btn-primary ps-btn-sm"
                                on:click=on_start_confirm
                                disabled=move || new_xpub.get().trim().is_empty() || loading_warnings.get()
                            >
                                "Rotate"
                            </button>
                        </div>
                    }})}

                    {move || confirming.get().then(|| {
                        let on_confirm_rotate = on_confirm_rotate.clone();
                        let on_retry_checks = on_retry_checks.clone();
                        view! {
                        <div class="rotation-confirm">
                            {move || view! {
                                <RotationWarnings
                                    loading=loading_warnings.get()
                                    outstanding=outstanding.get()
                                    other_stores=other_stores.get()
                                />
                            }}

                            {move || (!loading_warnings.get()
                                && (outstanding.get().is_none() || other_stores.get().is_none()))
                                .then(|| {
                                    let on_retry_checks = on_retry_checks.clone();
                                    view! {
                                        <div class="addresses-info">
                                            <IconInfo />
                                            <p style="color: var(--color-error)">
                                                "One of the checks above failed. Confirming is \
                                                 disabled until it succeeds - a rotation made \
                                                 without seeing these warnings can look complete \
                                                 when it is not."
                                            </p>
                                            <button
                                                class="ps-btn ps-btn-secondary ps-btn-sm"
                                                on:click=on_retry_checks
                                            >
                                                "Retry checks"
                                            </button>
                                        </div>
                                    }
                                })}

                            <div class="form-actions">
                                <button
                                    class="ps-btn ps-btn-primary ps-btn-sm"
                                    on:click=on_confirm_rotate
                                    disabled=move || {
                                        confirm_rotation_disabled(
                                            rotating.get(),
                                            loading_warnings.get(),
                                            &outstanding.get(),
                                            &other_stores.get(),
                                        )
                                    }
                                >
                                    {move || if rotating.get() { "Rotating..." } else { "Confirm rotation" }}
                                </button>
                                <button
                                    class="ps-btn ps-btn-secondary ps-btn-sm"
                                    on:click=move |_| set_confirming.set(false)
                                    disabled=move || rotating.get() || loading_warnings.get()
                                >
                                    "Cancel"
                                </button>
                            </div>
                        </div>
                    }})}
                </div>
            </div>

            {move || last_rotation.get().map(|response| {
                let rotations = response.rotations.clone();
                view! {
                    <div class="ps-card">
                        <div class="ps-card-header">
                            <h3>"Rotated "{response.methods_rotated}" payment method(s)"</h3>
                        </div>
                        <div class="ps-card-body">
                            <p class="form-help">"New key: "<code>{response.new_xpub_masked.clone()}</code></p>
                            <div class="payment-methods-table-container">
                                <table class="payment-methods-table">
                                    <thead>
                                        <tr>
                                            <th>"Asset"</th>
                                            <th>"Network"</th>
                                            <th>"Previous key"</th>
                                            <th>"Previous index"</th>
                                            <th>"Rotated at"</th>
                                        </tr>
                                    </thead>
                                    <tbody>
                                        {rotations.into_iter().map(|rotation| {
                                            let network = rotation.chain_id
                                                .as_ref()
                                                .map(|id| chain_name(id).to_string())
                                                .unwrap_or_else(|| "-".to_string());
                                            let asset = rotation.asset_symbol.clone().unwrap_or_else(|| "-".to_string());
                                            let rotated_display = format_date(&rotation.rotated_at.to_rfc3339());
                                            view! {
                                                <tr>
                                                    <td>{asset}</td>
                                                    <td>{network}</td>
                                                    <td><code>{rotation.previous_xpub_masked}</code></td>
                                                    <td><code>{rotation.previous_derivation_index}</code></td>
                                                    <td>{rotated_display}</td>
                                                </tr>
                                            }
                                        }).collect_view()}
                                    </tbody>
                                </table>
                            </div>
                        </div>
                    </div>
                }
            })}
        </div>
    }
}

#[component]
fn IconInfo() -> impl IntoView {
    view! {
        <svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <circle cx="12" cy="12" r="10"></circle>
            <line x1="12" y1="16" x2="12" y2="12"></line>
            <line x1="12" y1="8" x2="12.01" y2="8"></line>
        </svg>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::client::TestTransport;
    use std::sync::{Arc, Mutex};

    /// Polls `fut` to completion against a `TestTransport` that answers
    /// synchronously, mirroring `api::client::stores`'s own `block_on` - see
    /// that module for why a full executor would be dead weight here.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = std::pin::pin!(fut);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            if let std::task::Poll::Ready(value) = fut.as_mut().poll(&mut cx) {
                return value;
            }
        }
    }

    fn sample_wallet_json(store_id: &str, xpub_masked: &str) -> serde_json::Value {
        serde_json::json!({
            "store_id": store_id,
            "id": "11111111-1111-1111-1111-111111111111",
            "user_id": "00000000-0000-0000-0000-000000000001",
            "namespace": "eip155",
            "xpub_masked": xpub_masked,
            "derivation_index": 0,
            "name": null,
            "is_primary": false,
            "is_override": true,
            "created_at": "2026-01-01T00:00:00Z",
        })
    }

    fn sample_store_json(id: &str, name: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": name,
            "website": null,
            "owner_id": "00000000-0000-0000-0000-000000000001",
            "archived": false,
            "created_at": "2026-01-01T00:00:00Z",
        })
    }

    // =========================================================================
    // fetch_stores_sharing_wallet - drives the async function the component
    // actually calls, not just stores_sharing_wallet in isolation, so it
    // catches a wiring bug the pure helper's own tests cannot: whether a
    // failed fetch anywhere in the chain is reported as "unknown" rather than
    // silently read as "no other stores."
    // =========================================================================

    #[test]
    fn reports_the_other_store_sharing_the_current_wallet() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let other_id = "33333333-3333-3333-3333-333333333333".to_string();
        let sid = store_id.clone();
        let oid = other_id.clone();
        let transport: TestTransport = Arc::new(move |spec| {
            assert_eq!(spec.method, "GET");
            match spec.path.as_str() {
                p if p == format!("/api/stores/{}/wallet", sid) => {
                    Ok(sample_wallet_json(&sid, "xpub6D4B...eacc"))
                }
                "/api/stores" => Ok(serde_json::json!([
                    sample_store_json(&sid, "This Store"),
                    sample_store_json(&oid, "Coffee Shop"),
                ])),
                p if p == format!("/api/stores/{}/wallet", oid) => {
                    Ok(sample_wallet_json(&oid, "xpub6D4B...eacc"))
                }
                other => panic!("unexpected path {other}"),
            }
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        assert_eq!(sharing, Some(vec!["Coffee Shop".to_string()]));
    }

    #[test]
    fn reports_none_shared_when_no_other_store_matches() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let other_id = "33333333-3333-3333-3333-333333333333".to_string();
        let sid = store_id.clone();
        let oid = other_id.clone();
        let transport: TestTransport = Arc::new(move |spec| match spec.path.as_str() {
            p if p == format!("/api/stores/{}/wallet", sid) => {
                Ok(sample_wallet_json(&sid, "xpub6D4B...eacc"))
            }
            "/api/stores" => Ok(serde_json::json!([
                sample_store_json(&sid, "This Store"),
                sample_store_json(&oid, "Flower Shop"),
            ])),
            p if p == format!("/api/stores/{}/wallet", oid) => {
                Ok(sample_wallet_json(&oid, "xpub6ZZZ...9999"))
            }
            other => panic!("unexpected path {other}"),
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        assert_eq!(sharing, Some(Vec::new()));
    }

    #[test]
    fn reports_unknown_rather_than_empty_when_the_current_wallet_fetch_fails() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let transport: TestTransport = Arc::new(|_| {
            Err(ApiError::Http {
                status: 500,
                message: String::new(),
            })
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        // This is the case the review flagged: a failed fetch must not read
        // as "Some(vec![])" (checked, nothing found) - that is indistinguishable
        // from a real "no other stores" answer.
        assert_eq!(sharing, None);
    }

    #[test]
    fn reports_unknown_rather_than_a_short_list_when_one_candidate_store_fails() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let other_id = "33333333-3333-3333-3333-333333333333".to_string();
        let sid = store_id.clone();
        let oid = other_id.clone();
        let calls = Arc::new(Mutex::new(0u32));
        let calls_clone = calls.clone();
        let transport: TestTransport = Arc::new(move |spec| match spec.path.as_str() {
            p if p == format!("/api/stores/{}/wallet", sid) => {
                Ok(sample_wallet_json(&sid, "xpub6D4B...eacc"))
            }
            "/api/stores" => Ok(serde_json::json!([
                sample_store_json(&sid, "This Store"),
                sample_store_json(&oid, "Coffee Shop"),
            ])),
            p if p == format!("/api/stores/{}/wallet", oid) => {
                *calls_clone.lock().unwrap() += 1;
                Err(ApiError::Network("timeout".to_string()))
            }
            other => panic!("unexpected path {other}"),
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        assert_eq!(sharing, None);
        // Confirms the failing lookup actually ran, rather than the whole
        // function short-circuiting before it got there for an unrelated reason.
        assert_eq!(*calls.lock().unwrap(), 1);
    }

    #[test]
    fn treats_a_walletless_candidate_store_as_not_sharing_rather_than_unknown() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let walletless_id = "33333333-3333-3333-3333-333333333333".to_string();
        let sharing_id = "44444444-4444-4444-4444-444444444444".to_string();
        let sid = store_id.clone();
        let wid = walletless_id.clone();
        let hid = sharing_id.clone();
        let transport: TestTransport = Arc::new(move |spec| match spec.path.as_str() {
            p if p == format!("/api/stores/{}/wallet", sid) => {
                Ok(sample_wallet_json(&sid, "xpub6D4B...eacc"))
            }
            "/api/stores" => Ok(serde_json::json!([
                sample_store_json(&sid, "This Store"),
                sample_store_json(&wid, "No Wallet Yet"),
                sample_store_json(&hid, "Coffee Shop"),
            ])),
            // No override, no account primary - an ordinary state for a
            // store that has never had a payment method set up, not a
            // fetch failure.
            p if p == format!("/api/stores/{}/wallet", wid) => Err(ApiError::Http {
                status: 404,
                message: String::new(),
            }),
            p if p == format!("/api/stores/{}/wallet", hid) => {
                Ok(sample_wallet_json(&hid, "xpub6D4B...eacc"))
            }
            other => panic!("unexpected path {other}"),
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        // The walletless store is silently excluded, not treated as a
        // reason the whole check is "unknown" - and the store that
        // genuinely shares the key is still reported.
        assert_eq!(sharing, Some(vec!["Coffee Shop".to_string()]));
    }

    #[test]
    fn reports_no_other_stores_rather_than_unknown_when_the_store_itself_has_no_wallet() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let sid = store_id.clone();
        let transport: TestTransport = Arc::new(move |spec| match spec.path.as_str() {
            // No override, no account primary for the store being rotated -
            // an ordinary state (the "Rotate wallet key" card renders
            // whether or not a wallet resolved), not a fetch failure.
            p if p == format!("/api/stores/{}/wallet", sid) => Err(ApiError::Http {
                status: 404,
                message: String::new(),
            }),
            other => panic!("unexpected path {other}"),
        });
        let api = ApiClient::with_test_transport("", transport);

        let sharing = block_on(fetch_stores_sharing_wallet(&api, &store_id));

        // Nothing can share a wallet that does not exist yet - this is
        // answered, not unknown, and must not read as a fetch failure that
        // blocks confirmation.
        assert_eq!(sharing, Some(Vec::new()));
    }

    // =========================================================================
    // fetch_outstanding_invoice_count - drives the async function the
    // component actually calls, since the pending/processing sum has to
    // read as "unknown" rather than a low number when either fetch fails.
    // =========================================================================

    #[test]
    fn sums_every_watched_status_across_the_calls() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let sid = store_id.clone();
        let transport: TestTransport = Arc::new(move |spec| {
            assert_eq!(spec.method, "GET");
            if spec.path == format!("/api/invoices?store_id={sid}&status=pending&limit=1&offset=0")
            {
                Ok(serde_json::json!({ "total": 3, "invoices": [] }))
            } else if spec.path
                == format!("/api/invoices?store_id={sid}&status=processing&limit=1&offset=0")
            {
                Ok(serde_json::json!({ "total": 2, "invoices": [] }))
            } else if spec.path
                == format!("/api/invoices?store_id={sid}&status=partially_paid&limit=1&offset=0")
            {
                Ok(serde_json::json!({ "total": 1, "invoices": [] }))
            } else {
                panic!("unexpected path {}", spec.path);
            }
        });
        let api = ApiClient::with_test_transport("", transport);

        let count = block_on(fetch_outstanding_invoice_count(&api, &store_id));

        assert_eq!(count, Some(6));
    }

    #[test]
    fn reports_unknown_rather_than_a_low_count_when_a_fetch_fails() {
        let store_id = "22222222-2222-2222-2222-222222222222".to_string();
        let sid = store_id.clone();
        let transport: TestTransport = Arc::new(move |spec| {
            if spec.path == format!("/api/invoices?store_id={sid}&status=pending&limit=1&offset=0")
            {
                Ok(serde_json::json!({ "total": 3, "invoices": [] }))
            } else {
                // The "processing" fetch fails - a regression that read this
                // as "0 processing" would report 3 outstanding instead of
                // "could not check," understating exposure after a
                // compromise.
                Err(ApiError::Network("timeout".to_string()))
            }
        });
        let api = ApiClient::with_test_transport("", transport);

        let count = block_on(fetch_outstanding_invoice_count(&api, &store_id));

        assert_eq!(count, None);
    }

    // =========================================================================
    // pre_rotation_checks - the private-key gate runs before any request
    // =========================================================================

    fn counting_transport() -> (TestTransport, Arc<Mutex<usize>>) {
        let count = Arc::new(Mutex::new(0usize));
        let c = count.clone();
        let transport: TestTransport = Arc::new(move |_spec| {
            *c.lock().unwrap() += 1;
            Err(ApiError::Network("unreachable".to_string()))
        });
        (transport, count)
    }

    #[test]
    fn xprv_is_rejected_before_any_request() {
        for key in [
            "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4s",
            "tprv8ZgxMBicQKsPd",
        ] {
            let (transport, count) = counting_transport();
            let api = ApiClient::with_test_transport("", transport);

            let result = block_on(pre_rotation_checks(&api, "store-1", key));

            assert_eq!(result, Err(PRIVATE_KEY_MESSAGE));
            assert_eq!(*count.lock().unwrap(), 0, "{key} reached the transport");
        }
    }

    #[test]
    fn a_public_key_goes_on_to_the_checks() {
        let (transport, count) = counting_transport();
        let api = ApiClient::with_test_transport("", transport);

        let result = block_on(pre_rotation_checks(&api, "store-1", "xpub6D4BDPcP2GT"));

        assert_eq!(result, Ok((None, None)));
        assert!(*count.lock().unwrap() > 0);
    }

    // =========================================================================
    // RotationWarnings markup
    // =========================================================================

    fn render_warnings(outstanding: Option<i64>, other_stores: Option<Vec<String>>) -> String {
        view! {
            <RotationWarnings loading=false outstanding=outstanding other_stores=other_stores />
        }
        .to_html()
    }

    #[test]
    fn other_stores_warning_names_a_store_sharing_the_key() {
        let html = render_warnings(Some(0), Some(vec!["Shop B".to_string()]));
        assert!(html.contains("Rotation is per store"));
        assert!(html.contains("Shop B"));
    }

    #[test]
    fn other_stores_warning_is_absent_when_none_share_the_key() {
        let html = render_warnings(Some(0), Some(Vec::new()));
        assert!(!html.contains("Rotation is per store"));
        assert!(!html.contains("Could not check whether other stores"));
    }

    #[test]
    fn in_flight_warning_says_the_old_key_and_shows_the_count() {
        let html = render_warnings(Some(7), Some(Vec::new()));
        assert!(html.contains("old, replaced key"));
        assert!(!html.contains("current key"));
        assert!(html.contains("Currently outstanding: 7."));
        assert!(html.contains("Derivation indices are not reset"));
    }

    #[test]
    fn a_failed_count_is_not_shown_as_zero() {
        let html = render_warnings(None, Some(Vec::new()));
        assert!(html.contains("Could not check how many"));
        assert!(!html.contains("Currently outstanding"));
    }

    // =========================================================================
    // rotation_error_message
    // =========================================================================

    #[test]
    fn names_a_pasted_private_key_when_the_server_sent_no_message() {
        let err = ApiError::Http {
            status: 400,
            message: String::new(),
        };
        let message = rotation_error_message(&err, "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4s");
        assert!(message.contains("private key"));
    }

    #[test]
    fn prefers_the_servers_own_message_even_over_a_private_key_guess() {
        let err = ApiError::Http {
            status: 400,
            message: "unsupported namespace".to_string(),
        };
        let message = rotation_error_message(&err, "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4s");
        assert_eq!(message, "unsupported namespace");
    }

    #[test]
    fn falls_back_to_a_generic_malformed_key_message() {
        let err = ApiError::Http {
            status: 400,
            message: String::new(),
        };
        let message = rotation_error_message(&err, "not-a-key-at-all");
        assert!(message.contains("extended public key"));
    }

    #[test]
    fn passes_through_a_non_http_error() {
        let err = ApiError::Network("timeout".to_string());
        let message = rotation_error_message(&err, "xpub6D4B...eacc");
        assert_eq!(message, err.to_string());
    }

    // =========================================================================
    // looks_like_a_private_key
    // =========================================================================

    #[test]
    fn detects_mainnet_and_testnet_private_key_prefixes() {
        assert!(looks_like_a_private_key(
            "xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4stbPy6cq4o..."
        ));
        assert!(looks_like_a_private_key("tprv8ZgxMBicQKsPd..."));
    }

    #[test]
    fn accepts_leading_and_trailing_whitespace() {
        assert!(looks_like_a_private_key(
            "  xprv9s21ZrQH143K3QTDL4LXw2F7HEK3wJUD2nW2nRk4stbPy6cq4o...  "
        ));
    }

    #[test]
    fn does_not_flag_a_public_key() {
        assert!(!looks_like_a_private_key(
            "xpub6DCoCpSuQZB2jawqnGMEPS63ePKWkwWPH4TU45Q7LPXWuNd8TMtVxRrgjtEshuqpK3mdhaWHPFsBngh5GFZaM6si3yZdUsT8ddYM3PwnATt"
        ));
    }

    #[test]
    fn does_not_flag_unrelated_garbage() {
        assert!(!looks_like_a_private_key("not-a-key-at-all"));
        assert!(!looks_like_a_private_key(""));
    }

    // =========================================================================
    // stores_sharing_wallet
    // =========================================================================

    #[test]
    fn finds_other_stores_on_the_same_masked_xpub() {
        let resolved = vec![
            ("store-2", "Coffee Shop", "xpub6D4B...eacc"),
            ("store-3", "Book Store", "xpub6D4B...eacc"),
            ("store-4", "Flower Shop", "xpub6ZZZ...9999"),
        ];
        let sharing = stores_sharing_wallet("xpub6D4B...eacc", "store-1", resolved.into_iter());
        assert_eq!(
            sharing,
            vec!["Coffee Shop".to_string(), "Book Store".to_string()]
        );
    }

    #[test]
    fn excludes_the_store_being_rotated_even_if_it_appears_in_the_input() {
        let resolved = vec![("store-1", "This Store", "xpub6D4B...eacc")];
        let sharing = stores_sharing_wallet("xpub6D4B...eacc", "store-1", resolved.into_iter());
        assert!(sharing.is_empty());
    }

    #[test]
    fn empty_when_nothing_else_shares_the_key() {
        let resolved = vec![("store-2", "Coffee Shop", "xpub6ZZZ...9999")];
        let sharing = stores_sharing_wallet("xpub6D4B...eacc", "store-1", resolved.into_iter());
        assert!(sharing.is_empty());
    }

    // =========================================================================
    // confirm_rotation_disabled - the boolean the "Confirm rotation" button's
    // `disabled` attribute is wired to. Both warnings resolving is what tells
    // the operator whether they're actually safe, so this must stay blocked
    // until neither is unknown, not just until neither is still loading.
    // =========================================================================

    #[test]
    fn enabled_once_both_checks_resolve() {
        assert!(!confirm_rotation_disabled(
            false,
            false,
            &Some(0),
            &Some(Vec::new())
        ));
    }

    #[test]
    fn disabled_while_rotation_is_in_flight() {
        assert!(confirm_rotation_disabled(
            true,
            false,
            &Some(0),
            &Some(Vec::new())
        ));
    }

    #[test]
    fn disabled_while_warnings_are_still_loading() {
        assert!(confirm_rotation_disabled(
            false,
            true,
            &Some(0),
            &Some(Vec::new())
        ));
    }

    #[test]
    fn disabled_when_the_outstanding_invoice_check_failed() {
        assert!(confirm_rotation_disabled(
            false,
            false,
            &None,
            &Some(Vec::new())
        ));
    }

    #[test]
    fn disabled_when_the_other_stores_check_failed() {
        assert!(confirm_rotation_disabled(false, false, &Some(0), &None));
    }

    // =========================================================================
    // xpub_input_disabled - must lock the moment checks start, not once
    // `confirming` turns true, or a pasted xprv can slip in while the
    // checks for the value that was actually typed are still in flight.
    // =========================================================================

    #[test]
    fn xpub_input_locked_while_checks_are_running_even_before_confirming() {
        // This is the regression: checks are running (loading_warnings) but
        // confirming hasn't flipped yet. The old `confirming.get()`-only
        // condition left the input editable right here.
        assert!(xpub_input_disabled(false, true));
    }

    #[test]
    fn xpub_input_locked_once_confirming() {
        assert!(xpub_input_disabled(true, false));
    }

    #[test]
    fn xpub_input_editable_when_idle() {
        assert!(!xpub_input_disabled(false, false));
    }
}
