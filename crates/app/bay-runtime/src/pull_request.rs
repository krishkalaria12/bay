//! A tab's current GitHub pull request, resolved only from this Space's live folders.

use bay_live::{CompletionState, FolderKind, LiveItem, LiveState, refresh};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Draft,
    Open,
    Merged,
    Closed,
}

fn identity(page: &url::Url) -> Option<(&str, u64)> {
    if page.scheme() != "https"
        || page.host_str() != Some("github.com")
        || page.port().is_some()
        || !page.username().is_empty()
        || page.password().is_some()
    {
        return None;
    }
    let (repo, rest) = page.path().strip_prefix('/')?.rsplit_once("/pull/")?;
    let (owner, name) = repo.split_once('/')?;
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    let (number, view) = rest.split_once('/').unwrap_or((rest, ""));
    if !number.bytes().all(|b| b.is_ascii_digit())
        || !matches!(
            view.trim_end_matches('/'),
            "" | "files" | "checks" | "commits" | "changes"
        )
    {
        return None;
    }
    Some((repo, number.parse().ok().filter(|&n| n > 0)?))
}

/// Re-evaluate from the URL on each draw. A live item's original tab binding survives navigation.
/// Failed refreshes keep cached rows for offline use, but those rows can't confirm a PR's status.
pub fn status(live: &LiveState, space: &str, url: &str, now: i64) -> Option<Status> {
    if bay_state::store::is_incognito_space(space) {
        return None;
    }
    let account = live.accounts.get("github")?;
    let page = url::Url::parse(url).ok()?;
    let (repo, number) = identity(&page)?;
    let matches = |item: &LiveItem| {
        item.source == "github"
            && item
                .pr
                .as_ref()
                .is_some_and(|pr| pr.number == number && pr.repo.eq_ignore_ascii_case(repo))
    };
    live.folders
        .values()
        .filter(|f| {
            f.space_id == space
                && f.kind == FolderKind::PullRequests
                && f.sources.iter().any(|s| s == "github")
        })
        .filter_map(|f| {
            let status = live.status.get(&f.id)?;
            let fetched = status.last_fetch?;
            if status.error.is_some()
                || fetched < account.connected_at
                || !(0..refresh::refresh_interval_ms(f.kind) + refresh::SWEEP_MS as i64)
                    .contains(&now.saturating_sub(fetched))
            {
                return None;
            }
            // During the completion animation the old open row still exists. Only trust an
            // explicit resolution from this refresh. Reviewed doesn't say open or closed.
            if let Some(done) = live
                .completed
                .get(&f.id)
                .and_then(|list| list.iter().find(|c| matches(&c.item)))
            {
                return Some((
                    fetched,
                    match done.state {
                        CompletionState::Merged if done.at == fetched => Some(Status::Merged),
                        CompletionState::Closed if done.at == fetched => Some(Status::Closed),
                        _ => None,
                    },
                ));
            }
            let item = live.items_of(&f.id).iter().find(|it| matches(it))?;
            // The completed list is bounded. If several PRs left at once the animating
            // row may already have lost its resolution, so never treat it as still open.
            if live
                .completing
                .get(&f.id)
                .is_some_and(|ids| ids.contains(&item.id))
            {
                return Some((fetched, None));
            }
            let draft = item.pr.as_ref()?.draft;
            Some((
                fetched,
                Some(if draft { Status::Draft } else { Status::Open }),
            ))
        })
        .max_by_key(|(at, _)| *at)
        .and_then(|(_, status)| status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_live::{LiveErrorKind, StatusError};
    use serde_json::json;

    const URL: &str = "https://github.com/Acme/bay/pull/42";
    fn folder() -> LiveState {
        let mut live = LiveState::default();
        live.create_folder("pr".into(), "work", FolderKind::PullRequests, None, 1);
        live.set_account(
            "github",
            Some(serde_json::from_value(json!({"login":"octo"})).unwrap()),
        );
        let item = serde_json::from_value(json!({
            "id":"github:node", "source":"github", "url":URL, "title":"Test",
            "pr":{"number":42, "repo":"acme/Bay", "author":"octo", "mergeable":"unknown"}
        }))
        .unwrap();
        live.apply_fetch(
            "pr",
            vec![item],
            &Default::default(),
            5,
            &Default::default(),
        );
        live
    }

    #[test]
    fn follows_the_current_url_across_subpages_and_rejects_lookalikes() {
        let mut live = folder();
        for suffix in [
            "",
            "/",
            "#discussion",
            "/files?diff=split#file",
            "/checks/",
            "/commits",
            "/changes",
        ] {
            assert_eq!(
                status(&live, "work", &format!("{URL}{suffix}"), 6),
                Some(Status::Open)
            );
        }
        live.items.get_mut("pr").unwrap()[0]
            .pr
            .as_mut()
            .unwrap()
            .draft = true;
        assert_eq!(status(&live, "work", URL, 6), Some(Status::Draft));
        for url in [
            "https://github.com/acme/bay/issues/42",
            "https://github.com/acme/bay/pull/420",
            "https://github.com/acme/bay/pull/42.patch",
            "https://github.com/acme/bay/pull/42/other",
            "https://github.com/other/bay/pull/42",
            "https://github.com/acme/other/pull/42",
            "https://github.com.example/acme/bay/pull/42",
            "https://user@github.com/acme/bay/pull/42",
        ] {
            assert_eq!(status(&live, "work", url, 6), None, "{url}");
        }
    }

    #[test]
    fn completion_supersedes_the_animating_row_and_reopening_replaces_it() {
        for (state, expected) in [
            (CompletionState::Merged, Some(Status::Merged)),
            (CompletionState::Closed, Some(Status::Closed)),
            (CompletionState::Reviewed, None),
        ] {
            let mut live = folder();
            let open = live.items_of("pr").to_vec();
            let gone = [("github:node".into(), state)].into();
            live.apply_fetch("pr", vec![], &gone, 10, &Default::default());
            assert_eq!(status(&live, "work", URL, 11), expected);
            live.finish_completing("pr", &["github:node".into()]);
            assert_eq!(status(&live, "work", URL, 12), expected);
            live.apply_fetch("pr", open, &Default::default(), 15, &Default::default());
            assert_eq!(status(&live, "work", URL, 16), Some(Status::Open));
        }
    }

    #[test]
    fn the_completion_archive_is_not_a_fresh_answer() {
        let mut live = folder();
        let gone = [("github:node".into(), CompletionState::Closed)].into();
        live.apply_fetch("pr", vec![], &gone, 10, &Default::default());
        let completed = live.completed.remove("pr").unwrap();
        assert_eq!(status(&live, "work", URL, 11), None);
        live.completed.insert("pr".into(), completed);
        live.finish_completing("pr", &["github:node".into()]);
        live.apply_fetch("pr", vec![], &Default::default(), 20, &Default::default());
        assert_eq!(status(&live, "work", URL, 21), None);
    }

    #[test]
    fn stale_inaccessible_and_cross_space_rows_never_supply_a_status() {
        let mut live = folder();
        assert_eq!(status(&live, "other", URL, 6), None);
        assert_eq!(status(&live, "work", URL, 300_000), None);
        let restored = LiveState::load(Some(&live.save_into_checked(None).unwrap()));
        assert_eq!(status(&restored, "work", URL, 6), None);
        live.set_error(
            "pr",
            StatusError {
                source: "github".into(),
                kind: LiveErrorKind::Network,
                message: String::new(),
            },
        );
        assert_eq!(status(&live, "work", URL, 6), None);
        live.apply_fetch("pr", vec![], &Default::default(), 7, &Default::default());
        assert_eq!(status(&live, "work", URL, 8), None);
        let mut live = folder();
        live.accounts.get_mut("github").unwrap().connected_at = 6;
        assert_eq!(status(&live, "work", URL, 7), None);
        live.set_account("github", None);
        assert_eq!(status(&live, "work", URL, 6), None);
    }
}
