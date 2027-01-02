use super::*;
use crate::domain::{AppCommand, ErrorCode};
use crate::ui::{UiResponse, UiResponseEnvelope};
use std::collections::VecDeque;

#[derive(Clone, Copy, PartialEq)]
enum Outcome {
    Updated,
    Failed,
    Skipped,
}

#[derive(Default)]
pub(crate) struct SubscriptionBatch {
    queue: VecDeque<ProfileId>,
    request: Option<u64>,
    results: HashMap<ProfileId, Outcome>,
}

impl SubscriptionBatch {
    pub(super) fn running(&self) -> bool {
        self.request.is_some() || !self.queue.is_empty()
    }

    pub(super) fn button_label(&self, lang: Lang) -> String {
        if !self.running() {
            return tr(lang, "profiles.batch.all").into();
        }
        let done = self.results.len();
        let total = done + self.queue.len() + usize::from(self.request.is_some());
        i18n::fmt(
            lang,
            "profiles.batch.progress",
            &[("done", &done.to_string()), ("total", &total.to_string())],
        )
    }

    pub(super) fn label(&self, id: &ProfileId, lang: Lang) -> Option<&'static str> {
        let key = match self.results.get(id)? {
            Outcome::Updated => "profiles.batch.updated",
            Outcome::Failed => "profiles.batch.failed",
            Outcome::Skipped => "profiles.batch.skipped",
        };
        Some(tr(lang, key))
    }

    // Only a response to our current write advances the queue. Tray and scheduled
    // refreshes can deliver unsolicited responses for the same profile.
    pub(crate) fn record(&mut self, envelope: &UiResponseEnvelope) -> bool {
        let UiResponse::Profile {
            request: AppCommand::UpdateRemoteProfile { id },
            result,
        } = &envelope.response
        else {
            return false;
        };
        if self.request.is_none() || self.request != envelope.request_id {
            if !self.running() {
                self.results.remove(id);
            }
            return false;
        }
        self.request = None;
        let outcome = match result {
            Ok(_) => Outcome::Updated,
            Err(err)
                if err.code == ErrorCode::Conflict
                    && err.message == crate::config::PROFILE_UPDATE_IN_PROGRESS =>
            {
                Outcome::Skipped
            }
            Err(_) => Outcome::Failed,
        };
        self.results.insert(id.clone(), outcome);
        true
    }

    fn summary(&self, lang: Lang) -> Notification {
        let count = |outcome| {
            self.results
                .values()
                .filter(|&&value| value == outcome)
                .count()
        };
        let failed = count(Outcome::Failed);
        let skipped = count(Outcome::Skipped);
        let mut text = i18n::fmt(
            lang,
            "profiles.batch.summary",
            &[
                ("ok", &count(Outcome::Updated).to_string()),
                ("failed", &failed.to_string()),
                ("skipped", &skipped.to_string()),
            ],
        );
        if failed > 0 {
            text.push(' ');
            text.push_str(tr(lang, "profiles.batch.retry"));
            Notification::warning(text).autohide(false)
        } else {
            Notification::success(text)
        }
    }
}

impl MainView {
    pub(super) fn update_all_subscriptions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles_page.batch.running()
            || self.is_pending(&["profile_write"])
            || self.state.connection_notice.is_some()
        {
            return;
        }
        // Keep order stable and apply the active profile last. Each write reuses
        // the daemon scheduler, validation, rollback and unchanged-core checks.
        let mut queue: VecDeque<_> = self
            .state
            .profiles
            .iter()
            .filter(|p| matches!(p.source, ProfileSource::Remote { .. }))
            .map(|p| p.id.clone())
            .collect();
        if queue.is_empty() {
            return;
        }
        if let Some(index) = queue
            .iter()
            .position(|id| Some(id) == self.state.selected_profile.as_ref())
            && let Some(active) = queue.remove(index)
        {
            queue.push_back(active);
        }
        self.profiles_page.batch = SubscriptionBatch {
            queue,
            ..Default::default()
        };
        self.advance_subscription_batch(window, cx);
    }

    pub(crate) fn advance_subscription_batch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.profiles_page.batch.queue.pop_front() {
            let request = self.dispatch_sheet_request(UiAction::UpdateSubscriptionInBatch(id), cx);
            if request.is_none() {
                // The transport has already surfaced the failure. Do not report
                // completion for subscriptions we could not dispatch.
                self.profiles_page.batch = Default::default();
                return;
            }
            self.profiles_page.batch.request = request;
        } else {
            window.push_notification(self.profiles_page.batch.summary(self.lang()), cx);
            self.dispatch(UiAction::RefreshProfiles, cx);
        }
    }
}
