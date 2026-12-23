//! Commits a draft on top of the hint branch, tags it and pushes that one tag.

use crate::check::{self, Draft, Site};
use crate::git::Git;
use crate::snapshot::Snapshot;
use crate::{fail, read_json, write, Result};

pub use crate::git::{TOKEN_ENV_FILE_REL, TOKEN_KEY};

/// Author, committer and tagger of published objects; no real person appears.
pub const SYNTHETIC_NAME: &str = "easy-vllm-simulator";
const HINT_BRANCH: &str = "refs/heads/hint";

/// The user's approval to publish.
pub enum Approval<'a> {
    /// The user's own words.
    Said(&'a str),
    /// A campaign that approved this cell in advance.
    Campaign { id: &'a str, cell: &'a str },
}

fn check_campaign(site: &Site, draft: &Draft, id: &str, cell: &str) -> Result<()> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return fail(format!("캠페인 이름이 잘못되었습니다: {id}"));
    }
    if cell != draft.config {
        return fail(format!(
            "--cell {cell} 은 이 초안의 설정 {} 이 아닙니다.",
            draft.config
        ));
    }
    let campaign =
        crate::compose::read_yaml(&site.workspace.join(format!("campaigns/{id}/campaign.yaml")))?;
    let approved = campaign["hint_targets"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|target| {
            let listed = target["cells"]
                .as_array()
                .is_some_and(|c| c.iter().any(|v| v == cell));
            let filled = ["approved_by", "approved_utc", "source"].iter().all(|k| {
                target["approval"][k]
                    .as_str()
                    .is_some_and(|v| !v.trim().is_empty())
            });
            listed && filled
        });
    if approved {
        Ok(())
    } else {
        fail(format!(
            "캠페인 {id} 의 hint_targets 에 {cell} 의 승인이 없습니다. 사용자에게 물어보세요."
        ))
    }
}

fn create_tag(
    draft: &mut Draft,
    snapshot: &Snapshot,
    git: &Git<'_>,
    site: &Site,
) -> Result<String> {
    let rows = git.ls_remote(&site.remote, HINT_BRANCH)?;
    let Some((guide, _)) = rows.into_iter().find(|(_, r)| r == HINT_BRANCH) else {
        return fail("원격에 hint 브랜치(안내문)가 없습니다. 안내문을 먼저 올려야 합니다.");
    };
    git.out(&[
        "fetch",
        "-q",
        "--no-tags",
        "--refmap=",
        &site.remote,
        HINT_BRANCH,
    ])?;
    let email = ["hints", "easy-vllm.invalid"].join("@");
    let identity = [
        ("GIT_AUTHOR_NAME", SYNTHETIC_NAME),
        ("GIT_AUTHOR_EMAIL", email.as_str()),
        ("GIT_COMMITTER_NAME", SYNTHETIC_NAME),
        ("GIT_COMMITTER_EMAIL", email.as_str()),
    ];
    let commit = git.out_with(
        &[
            "commit-tree",
            &snapshot.tree,
            "-p",
            &guide,
            "-m",
            &draft.commit_message(),
        ],
        &identity,
    )?;
    let reference = format!("refs/tags/{}", draft.tag);
    if git
        .try_out(&["rev-parse", "--verify", "--quiet", &reference])
        .is_some()
    {
        // Left over from an interrupted push of this draft: the check refused a tag that is not `tag_object`.
        git.out(&["tag", "-d", &draft.tag])?;
    }
    let message = draft.dir.join("tag-message.txt");
    write(&message, &snapshot.message)?;
    let file = message.to_string_lossy();
    git.out_with(
        &[
            "-c",
            "tag.gpgSign=false",
            "tag",
            "-a",
            "--no-sign",
            "--cleanup=verbatim",
            "-F",
            &file,
            &draft.tag,
            &commit,
        ],
        &identity,
    )?;
    let object = git.out(&["rev-parse", &reference])?;
    let mut doc = read_json(&draft.dir.join("draft.json"))?;
    doc["tag_object"] = object.clone().into();
    write(&draft.dir.join("draft.json"), crate::json_text(&doc))?;
    draft.doc = doc;
    Ok(object)
}

/// Checks and publishes a draft. A tag already on the remote with the same content is left as it is.
///
/// # Errors
/// When approval is missing, a check blocks, or git fails. Running again continues.
pub fn push(draft: &mut Draft, site: &Site, approval: &Approval<'_>) -> Result<()> {
    match *approval {
        Approval::Said(words) if words.trim().is_empty() => {
            return fail("--approved 에 사용자의 말을 적으세요.")
        }
        Approval::Said(_) => {}
        Approval::Campaign { id, cell } => check_campaign(site, draft, id, cell)?,
    }
    // Everything checked and published below is this one tree, whatever happens to the folder meanwhile.
    let snapshot = Snapshot::take(draft, &site.git_dir)?;
    if snapshot.has_open_slots()? {
        return fail("README.md 와 JOURNEY.md 의 `<<작성: …>>` 자리를 모두 채운 뒤 올리세요.");
    }
    if draft.failed && snapshot.failure_reason()?.is_none() {
        return fail("README.md 첫머리에 `서빙 실패. 이유: …` 줄이 없습니다.");
    }
    let report = check::run(draft, &snapshot, site)?;
    let list = |rows: &[crate::Value]| {
        rows.iter()
            .map(|r| format!("\n  {}", check::row_text(r)))
            .collect::<String>()
    };
    if !report.blocked.is_empty() {
        return fail(format!("점검에서 막혔습니다:{}", list(&report.blocked)));
    }
    if report.unknown.iter().any(|u| u["kind"] == "duplicate-name") {
        return fail(format!(
            "이름 중복을 확인하지 못해 올리지 않습니다:{}",
            list(&report.unknown)
        ));
    }
    if matches!(approval, Approval::Campaign { .. }) && !report.unknown.is_empty() {
        return fail(format!(
            "확인하지 못한 것이 있습니다. 사용자에게 물어보세요:{}",
            list(&report.unknown)
        ));
    }
    check::print_rows("적어 둠", &report.noted);
    check::print_rows("확인 못 함", &report.unknown);
    if report.published {
        println!("원격에 같은 내용의 태그가 이미 있습니다: {}", draft.tag);
        return Ok(());
    }
    let git = Git::authenticated(&site.git_dir, &site.workspace, &site.remote);
    let object = create_tag(draft, &snapshot, &git, site)?;
    let reference = format!("refs/tags/{}", draft.tag);
    let refspec = format!("{reference}:{reference}");
    git.out(&[
        "push",
        "--no-follow-tags",
        "--no-recurse-submodules",
        &site.remote,
        &refspec,
    ])?;
    let rows = git.ls_remote(&site.remote, &reference)?;
    if !rows.iter().any(|(o, r)| *o == object && *r == reference) {
        return fail("푸시한 태그가 원격에서 확인되지 않습니다.");
    }
    println!("올렸습니다: {}", draft.tag);
    Ok(())
}
