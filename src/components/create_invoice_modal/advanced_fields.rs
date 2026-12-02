//! The collapsible "advanced options" block of the create-invoice modal:
//! the notification (webhook) URL and redirect URL fields plus their toggle.
//!
//! Takes the modal's own signals as props, so the modal still owns the form
//! state that its submit handler reads.

use leptos::prelude::*;

use super::icons::IconChevron;

#[component]
pub(super) fn AdvancedFields(
    show_advanced: ReadSignal<bool>,
    set_show_advanced: WriteSignal<bool>,
    notification_url: ReadSignal<String>,
    set_notification_url: WriteSignal<String>,
    redirect_url: ReadSignal<String>,
    set_redirect_url: WriteSignal<String>,
) -> impl IntoView {
    view! {
        <div class="form-advanced-toggle">
            <button
                type="button"
                class="ps-btn ps-btn-ghost ps-btn-sm"
                on:click=move |_| set_show_advanced.update(|v| *v = !*v)
            >
                <IconChevron expanded=show_advanced />
                {move || if show_advanced.get() { "Hide advanced options" } else { "Show advanced options" }}
            </button>
        </div>

        <Show when=move || show_advanced.get()>
            <div class="form-advanced-section">
                // Notification URL (Webhook)
                <div class="form-group">
                    <label class="form-label" for="ci-notification-url">"Notification URL"</label>
                    <input
                        type="url"
                        id="ci-notification-url"
                        class="form-input"
                        placeholder="https://example.com/webhook"
                        prop:value=move || notification_url.get()
                        on:input=move |ev| set_notification_url.set(event_target_value(&ev))
                    />
                    <p class="form-help">"Receives a POST when the invoice status changes."</p>
                </div>

                // Redirect URL
                <div class="form-group">
                    <label class="form-label" for="ci-redirect-url">"Redirect URL"</label>
                    <input
                        type="url"
                        id="ci-redirect-url"
                        class="form-input"
                        placeholder="https://example.com/thank-you"
                        prop:value=move || redirect_url.get()
                        on:input=move |ev| set_redirect_url.set(event_target_value(&ev))
                    />
                    <p class="form-help">"Customer is sent here after payment."</p>
                </div>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leptos::prelude::RenderHtml;

    fn render(expanded: bool) -> String {
        let (show_advanced, set_show_advanced) = signal(expanded);
        let (notification_url, set_notification_url) = signal(String::new());
        let (redirect_url, set_redirect_url) = signal(String::new());
        view! {
            <AdvancedFields
                show_advanced=show_advanced
                set_show_advanced=set_show_advanced
                notification_url=notification_url
                set_notification_url=set_notification_url
                redirect_url=redirect_url
                set_redirect_url=set_redirect_url
            />
        }
        .to_html()
    }

    #[test]
    fn collapsed_shows_only_the_toggle() {
        let html = render(false);
        assert!(html.contains("Show advanced options"), "{html}");
        assert!(html.contains("form-advanced-toggle"), "{html}");
        assert!(!html.contains("form-advanced-section"), "{html}");
        assert!(!html.contains("ci-notification-url"), "{html}");
        assert!(!html.contains("ci-redirect-url"), "{html}");
    }

    #[test]
    fn expanded_shows_both_url_fields() {
        let html = render(true);
        assert!(html.contains("Hide advanced options"), "{html}");
        assert!(html.contains("form-advanced-section"), "{html}");
        assert!(html.contains(r#"id="ci-notification-url""#), "{html}");
        assert!(html.contains(r#"id="ci-redirect-url""#), "{html}");
        assert!(html.contains("https://example.com/webhook"), "{html}");
        assert!(html.contains("https://example.com/thank-you"), "{html}");
    }
}
