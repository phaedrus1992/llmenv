//! The `SessionStart` flow of the adaptive recall.

use super::*;

/// `SessionStart`: reset per `source`, then send the wake-up pack and the scope set.
/// A continued session (resume, fork) gets no wake-up pack (#2142).
pub(in crate::hook_run) async fn session_start(
    ctx: &AdaptiveCtx<'_>,
    wake: Action,
    scope: Vec<Action>,
) -> anyhow::Result<crate::hook_run::HookText> {
    // One budget for every recall call of this start, the wake-up pack and the scope set alike.
    let deadline = Deadline::session_start(ctx.session_budget_secs);
    // The client holds the deadline, so every recall call of this start is bounded, and the breaker
    // counts a call that the budget cuts off (#4022).
    let bounded = ctx.client.clone().with_recall_deadline(Some(deadline));
    let ctx = &AdaptiveCtx {
        client: &bounded,
        ..*ctx
    };
    let reset = resets_ledger(ctx.payload["source"].as_str());
    let project = match &wake {
        Action::WakeUp(args) => args.project.clone(),
        _ => None,
    };
    let recall_project = project.clone();
    // One locked update, so a busy lock can never leave a pre-reset sent set in use.
    let resume = crate::hook_run::resume_cache::ResumeCache::from_payload(ctx.payload);
    let (updated, ledger_timing) = ctx.store.update_reporting_save(ctx.session_id, |l| {
        l.resume_cache = Some(resume);
        if reset {
            l.reset();
        }
        if project.is_some() {
            l.project = project;
        }
        l.sent_for(MAIN_AGENT)
    });
    if let Some(notice) = first_update_notice(FirstUpdate::of(updated.as_ref()), reset) {
        tracing::error!("session start ledger update failed (reset requested: {reset}): {notice}");
        agent_notice::record(notice);
    }
    let sent = updated.map_or_else(BTreeSet::new, |(sent, _saved)| sent);
    let queries: Vec<String> = scope.iter().map(query_key).collect();
    let mut saved = LastGood::open(
        ctx.state_dir,
        ctx.client.url(),
        recall_project.as_deref(),
        &queries,
        ctx.cache_max_age_hours,
        unix_now(),
    );
    // A resumed session already holds its pack, so it makes neither call (#2142). A failed
    // wake-up call must not discard the project memories that did load, so they are kept on the
    // error path below (#2756).
    let (wake, own) = if crate::hook_run::continues_session(ctx.payload) {
        (Ok(String::new()), String::new())
    } else {
        let (own, own_ok) = match &recall_project {
            Some(p) => project_memories(ctx.client, p).await,
            None => (String::new(), None),
        };
        let wake_call = wake.run(ctx.client, "", "");
        let wake_raw = within(Some(deadline), wake_call).await;
        // The wake-up is not a recall, so the breaker never skips it.
        // A wake-up that the budget cut off says nothing about the server, as for the recalls.
        let wake_answer = match &wake_raw {
            Ok(_) => Some(true),
            Err(e) if e.is::<crate::hook_run::recall_deadline::Cut>() => None,
            Err(_) => Some(false),
        };
        let wake = wake_raw.map(|reply| {
            let (kept, cut) = drop_cut_items(&reply.into_text());
            note_cut_items(cut);
            kept
        });
        // These two calls are not in the scope outcome, so the health ring counts them here.
        let results = [wake_answer, own_ok];
        let ok = results.iter().filter(|r| **r == Some(true)).count();
        let failed = results.iter().filter(|r| **r == Some(false)).count();
        crate::hook_run::recall_health::record(ctx.state_dir, ok, failed, unix_now());
        let own = match &mut saved {
            Some(s) => s.project_or_saved(own, own_ok),
            None => own,
        };
        let wake = match &mut saved {
            Some(s) => s.wake_or_saved(wake),
            None => wake,
        };
        (wake.map(|w| join_sections(&w, &own)), own)
    };
    // Claude Code spills output over about 10 KB to a file, so the scope set gets
    // only the room that the wake-up pack leaves.
    let wake_bytes = pack_bytes(&wake, &own);
    let mut budget = RecallBudget::new(RECALL_BUDGET_BYTES.saturating_sub(wake_bytes), sent);
    let scope_len = scope.len();
    let (outcome, unrun, answers) = run_scope(ctx, scope, &mut budget).await;
    if let Some(notice) = unrun {
        agent_notice::record(notice);
    }
    report(ctx, "session_start", &outcome, &budget);
    report_ledger("session_start", &ledger_timing);
    // Served records are not marked as sent, so the keys are read before they are added.
    let kept = budget.kept_keys();
    if let Some(s) = &mut saved {
        s.scope(answers, &mut budget);
    }
    let wake = match wake {
        Ok(text) => text,
        Err(e) => {
            // Reported here, before a return, because stderr from a hook never reaches the agent.
            tracing::error!(
                "session start: icm_wake_up failed, the wake-up pack is skipped: {e:#}"
            );
            agent_notice::record(format!(
                "llmenv: memory wake-up skipped: icm_wake_up failed ({}); the scope set still \
                 goes out. Fix: run `llmenv doctor` to check the memory server.",
                mcp_health::tidy_reason(&format!("{e:#}"))
            ));
            let empty = own.is_empty() && budget.kept_keys().is_empty();
            if (outcome.all_failed() || scope_len == 0) && empty {
                // An empty answer still replaces its saved part.
                if let Some(s) = saved {
                    s.finish();
                }
                return Err(e);
            }
            own
        }
    };
    // After the failure notices, so the notice about the saved copy is the last one.
    if let Some(s) = saved {
        s.finish();
    }
    let complete = outcome.complete();
    note_unless_saved(
        ctx.store.update(ctx.session_id, |l| {
            l.mark_sent(MAIN_AGENT, kept);
            if complete {
                l.set_scope_sent(MAIN_AGENT);
            }
        }),
        RECALL_STATE_UNSAVED,
    );
    let passthrough = if wake.is_empty() {
        Vec::new()
    } else {
        vec![wake]
    };
    Ok(budget.hook_text(passthrough))
}
