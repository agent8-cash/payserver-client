//! Warns the payer that only the selected chain is watched.

use leptos::prelude::*;

/// Names the chain the address is watched on. Takes a plain value so it can be
/// rendered without the checkout page's contexts.
#[component]
pub fn ChainWarning(chain: String) -> impl IntoView {
    view! {
        <p class="checkout-chain-warning" role="note">
            "Send only on " <strong>{chain}</strong> ". Funds sent on any other network are not detected."
        </p>
    }
}

#[cfg(test)]
mod tests {
    use super::ChainWarning;
    use leptos::prelude::*;

    #[test]
    fn warning_names_the_chain() {
        let html = view! { <ChainWarning chain="Base".to_string() /> }.to_html();
        assert!(html.contains("Base"));
        assert!(html.contains("Funds sent on any other network are not detected."));
    }

    #[test]
    fn warning_has_note_role() {
        let html = view! { <ChainWarning chain="Base".to_string() /> }.to_html();
        assert!(html.contains(r#"role="note""#));
        assert!(html.contains("checkout-chain-warning"));
    }
}
