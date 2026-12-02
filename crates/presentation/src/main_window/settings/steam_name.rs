use crate::profile::{Form, FormMessage};
use campfire_application::profile::Preferences;

/// A lookup may finish after the editor has changed or closed. Keep its exact
/// draft and request identity so only the still-current action can save a name.
#[derive(Default)]
pub(super) struct Import {
    generation: u64,
    pending: Option<(u64, Preferences)>,
    failed: bool,
}

impl Import {
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn failed(&self) -> bool {
        self.failed
    }

    pub(super) fn begin(&mut self, form: &Form) -> Option<u64> {
        if self.pending() || form.is_saving() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.pending = Some((self.generation, form.draft().clone()));
        self.failed = false;
        Some(self.generation)
    }

    pub(super) fn complete(
        &mut self,
        generation: u64,
        name: Option<String>,
        profile_open: bool,
        form: &mut Form,
    ) -> Option<Preferences> {
        let (current, draft) = self.pending.as_ref()?;
        if *current != generation {
            return None;
        }
        let applicable = profile_open && !form.is_saving() && form.draft() == draft;
        self.pending = None;
        if !applicable {
            return None;
        }
        let Some(name) = name.filter(|name| !name.trim().is_empty()) else {
            self.failed = true;
            return None;
        };
        form.update(FormMessage::NameChanged(name));
        form.update(FormMessage::Save)
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
        self.failed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProfileCopy;
    use campfire_application::profile::Language;

    fn form() -> Form {
        let copy = ProfileCopy {
            title: "",
            name: "",
            name_placeholder: "",
            language: "",
            language_name: "",
            save: "",
            saved: "",
            save_failed: "",
        };
        Form::new(
            Preferences {
                name: "Existing".into(),
                language: Language::Russian,
            },
            [copy; 2],
        )
    }

    #[test]
    fn current_lookup_saves_once_and_unavailable_name_keeps_the_profile() {
        let mut form = form();
        let mut import = Import::default();
        let first = import.begin(&form).unwrap();
        assert!(import.begin(&form).is_none());
        assert!(
            import
                .complete(first, Some("  ".into()), true, &mut form)
                .is_none()
        );
        assert!(import.failed());
        assert_eq!(form.draft().name, "Existing");
        assert!(!form.is_saving());

        let second = import.begin(&form).unwrap();
        assert!(!import.failed());
        let preferences = import
            .complete(second, Some("Steam friend".into()), true, &mut form)
            .unwrap();
        assert_eq!(preferences.name, "Steam friend");
        assert_eq!(preferences.language, Language::Russian);
        assert!(form.is_saving());
        assert_eq!(
            form.saved_name(),
            "Existing",
            "persistence still needs an acknowledgement"
        );
        assert!(
            import
                .complete(second, Some("Duplicate".into()), true, &mut form)
                .is_none()
        );
        assert!(form.complete_save(true));
        assert_eq!(form.saved_name(), "Steam friend");
    }

    #[test]
    fn late_lookup_does_not_replace_newer_edits_or_a_pending_manual_save() {
        for edit in [
            FormMessage::NameChanged("Manual name".into()),
            FormMessage::LanguageSelected(Language::English),
        ] {
            let mut form = form();
            let mut import = Import::default();
            let generation = import.begin(&form).unwrap();
            form.update(edit);
            let edited = form.draft().clone();
            assert!(
                import
                    .complete(generation, Some("Old lookup".into()), true, &mut form)
                    .is_none()
            );
            assert_eq!(form.draft(), &edited);
            assert!(!form.is_saving());
            assert!(!import.pending());
        }
        let mut form = form();
        form.update(FormMessage::NameChanged("Pending manual save".into()));
        let mut import = Import::default();
        let generation = import.begin(&form).unwrap();
        let saved = form.update(FormMessage::Save).unwrap();
        assert!(
            import
                .complete(generation, Some("Late Steam name".into()), true, &mut form)
                .is_none()
        );
        assert!(form.is_saving());
        assert_eq!(form.draft(), &saved);
    }

    #[test]
    fn leaving_the_editor_invalidates_the_result_and_cannot_consume_a_new_request() {
        let mut form = form();
        let mut import = Import::default();
        let closed = import.begin(&form).unwrap();
        assert!(
            import
                .complete(closed, Some("Hidden".into()), false, &mut form)
                .is_none()
        );
        assert_eq!(form.draft().name, "Existing");
        let cancelled = import.begin(&form).unwrap();
        import.cancel();
        let reopened = import.begin(&form).unwrap();
        assert_ne!(cancelled, reopened);
        assert!(
            import
                .complete(cancelled, Some("Stale".into()), true, &mut form)
                .is_none()
        );
        assert!(
            import.pending(),
            "stale completion cannot remove the new request"
        );
        assert_eq!(
            import
                .complete(reopened, Some("Current".into()), true, &mut form)
                .unwrap()
                .name,
            "Current"
        );
    }
}
