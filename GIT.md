# Git commits for Kerwham

One purpose per commit. A reviewer should be able to explain the change, verify it and reverse it without losing unrelated work.

## Choose the boundaries before editing

- Sketch the intended subjects in dependency order. Commit each finished step as you go when commits are authorized. A milestone or pull request can contain several commits.
- Keep a behavior change with its tests, required documentation and matching dependency or lockfile edits. Include a regression test with a bug fix. Keep every intermediate revision buildable. If splitting would break a revision, keep the coupled changes together.
- Separate independent features, unrelated cleanup, broad formatting and stand-alone upgrades. Split by purpose even when two changes touch the same file. A small, coherent fix can be one commit. Avoid arbitrary file or line limits.

## Write a subject that explains the change

Use `type(scope): imperative summary`. Name the subsystem and the concrete outcome. Choose feat, fix, refactor, perf, test, docs, build or ci. Add a short body when the reason, tradeoff or dependency needs explanation. Reject vague subjects like “updates”, “fix stuff” or “implement M0”.

## Example sequence for the first hardware probe

| Proposed subject | Evidence for this step |
| --- | --- |
| `build(probe): pin the Kerwham toolchain and lint policy` | Minimal build passes with its lockfile and lint policy. |
| `feat(capture): acquire frames from a selected SDR window` | Check frame timestamps, picker cancellation and window closure. |
| `feat(encoder): encode H.264 on the capture GPU` | Check adapter identity and rejection of a software encoder. |
| `feat(writer): validate MP4 before publishing the file` | Decode the saved clip. Verify failures leave existing files untouched. |

## Check each commit and the final history

1. Inspect `git status` and the index. Stage only intended files or use `git add -p` for selected hunks. Keep other people's staged and unstaged work intact. Review `git diff --cached` and run `git diff --cached --check` before committing. Exclude recordings, secrets, local paths and build output.
2. Verify the exact proposed snapshot without relying on later or unstaged work. Run the affected build and focused checks, or validate links for documentation. Fix failures before continuing. Mark unavailable device checks unverified. Run all applicable gates before review.
3. Review the series oldest first. Report each subject, short ID and checks, or the proposed split if no commits were made. Preserve distinct changes at merge. If squash is mandatory, open one pull request per logical change when authorized.

> This policy governs commit structure. It grants no permission to create a repository, rewrite history, push, merge or publish.
