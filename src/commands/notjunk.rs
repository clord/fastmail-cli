use crate::commands::SearchFilter;
use crate::commands::bulk::{print_dry_run, resolve_targets};
use crate::jmap::{authenticated_client, compute_keyword_update};
use crate::models::Output;

/// The inverse of `spam`: clear `$junk`, set `$notjunk`, and move the message
/// on (to the Inbox by default). With no ids and no filter it empties the
/// drop-box mailbox, so "drag it to NotJunk" is the whole manual step.
pub async fn notjunk_bulk(
    ids: Vec<String>,
    mut filter: SearchFilter,
    dropbox: String,
    to_name: Option<String>,
    to_id: Option<String>,
    limit: u32,
    dry_run: bool,
) -> anyhow::Result<()> {
    let mut client = authenticated_client().await?;

    if ids.is_empty() && filter.is_empty() {
        filter.mailbox = Some(dropbox);
    }
    let dest_id = match (to_name, to_id) {
        (_, Some(id)) => id,
        (Some(name), None) => client.find_mailbox(&name).await?.id,
        (None, None) => client.find_mailbox("inbox").await?.id,
    };

    let targets = resolve_targets(&mut client, ids, &filter, limit).await?;

    if dry_run {
        print_dry_run(
            &targets,
            &format!("mark as not junk and move to mailbox {dest_id}"),
        );
        return Ok(());
    }

    for email in &targets {
        let cleared = compute_keyword_update(&email.keywords, &["$junk".to_string()], true);
        let keywords = compute_keyword_update(&cleared, &["$notjunk".to_string()], false);
        if keywords != email.keywords {
            client.set_keywords(&email.id, keywords).await?;
        }
    }
    let target_ids: Vec<String> = targets.iter().map(|e| e.id.clone()).collect();
    client.move_emails(&target_ids, &dest_id).await?;

    Output::<()>::success_msg(format!(
        "Marked {} email(s) as not junk and moved to {}",
        target_ids.len(),
        dest_id
    ))
    .print();
    Ok(())
}
