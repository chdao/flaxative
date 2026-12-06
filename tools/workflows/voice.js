export const meta = {
  name: 'fluxer-native-voice',
  description: 'Implement the 26-task Voice plan (sub-project 2) of fluxer-native with implementer, reviewer and integrator agents following the plan dependency graph',
  phases: [
    { title: 'Implement', detail: 'one fresh agent per plan task, in its own worktree and task branch' },
    { title: 'Review', detail: 'cold-read of the diff against the plan task and spec; posts findings on the PR' },
    { title: 'Fix', detail: 'implementer addresses blocking findings (max 2 rounds)' },
    { title: 'Integrate', detail: 'rebase on voice, re-run ci, merge into the voice branch' },
  ],
}

const REPO = '~/src/fluxer-native'
const WT = '~/src/fluxer-native-wt'
const PLAN = 'docs/superpowers/plans/2026-11-11-voice.md'
const SPEC = 'docs/superpowers/specs/2026-11-11-fluxer-native-voice-design.md'
const OVERVIEW = 'docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md'

const TASKS = [
  { n: 1, slug: 'proto-voice-gateway', deps: [] },
  { n: 2, slug: 'proto-api-soundboard-rtc', deps: [1] },
  { n: 3, slug: 'audio-dsp', deps: [] },
  { n: 4, slug: 'audio-devices-mixer', deps: [3] },
  { n: 5, slug: 'audio-clips-chimes', deps: [4] },
  { n: 6, slug: 'core-voice-states', deps: [1] },
  { n: 7, slug: 'core-voice-connection', deps: [6] },
  { n: 8, slug: 'core-live-room-volumes', deps: [7] },
  { n: 9, slug: 'core-voice-settings-advert', deps: [8, 2] },
  { n: 10, slug: 'core-soundboard', deps: [9] },
  { n: 11, slug: 'core-calls-status', deps: [7] },
  { n: 12, slug: 'voice-session', deps: [7] },
  { n: 13, slug: 'voice-livekit-interop', deps: [12, 2] },
  { n: 14, slug: 'app-voice-runtime', deps: [4, 5, 10, 11, 12, 15] },
  { n: 15, slug: 'devserver-voice', deps: [1, 2] },
  { n: 16, slug: 'ui-voice-sidebar', deps: [6] },
  { n: 17, slug: 'ui-voice-panel', deps: [8] },
  { n: 18, slug: 'ui-call-view', deps: [16, 17, 10] },
  { n: 19, slug: 'ui-soundboard', deps: [18] },
  { n: 20, slug: 'ui-participant-menu', deps: [18] },
  { n: 21, slug: 'ui-voice-settings', deps: [9, 17] },
  { n: 22, slug: 'ui-dm-calls', deps: [11, 18] },
  { n: 23, slug: 'voice-e2ee', deps: [13, 9] },
  { n: 24, slug: 'parity-screenshots', deps: [19, 20, 21, 22] },
  { n: 25, slug: 'packaging-ci', deps: [14, 13] },
  { n: 26, slug: 'acceptance', deps: [14, 23, 24, 25] },
]

const IMPL_SCHEMA = {
  type: 'object',
  properties: {
    branch: { type: 'string' },
    worktree: { type: 'string' },
    issue: { type: ['integer', 'null'] },
    pr_index: { type: ['integer', 'null'] },
    ci_green: { type: 'boolean' },
    blocked: { type: 'boolean' },
    blocker: { type: 'string' },
    base_sha: { type: 'string' },
    notes: { type: 'string' },
  },
  required: ['branch', 'worktree', 'issue', 'pr_index', 'ci_green', 'blocked', 'blocker', 'notes'],
}

const REVIEW_SCHEMA = {
  type: 'object',
  properties: {
    approved: { type: 'boolean' },
    findings: {
      type: 'array',
      items: {
        type: 'object',
        properties: {
          severity: { type: 'string', enum: ['blocking', 'minor'] },
          file: { type: 'string' },
          summary: { type: 'string' },
        },
        required: ['severity', 'file', 'summary'],
      },
    },
    summary: { type: 'string' },
  },
  required: ['approved', 'findings', 'summary'],
}

const INTEGRATE_SCHEMA = {
  type: 'object',
  properties: {
    merged: { type: 'boolean' },
    voice_sha: { type: 'string' },
    notes: { type: 'string' },
  },
  required: ['merged', 'voice_sha', 'notes'],
}

const common = (t) => `
You are working on the Rust project at ${REPO} (NOT the current working directory). Start by reading, in this order:
1. ${REPO}/CLAUDE.md — the agent contract; every rule in it applies to you.
2. ${REPO}/${PLAN} — read "Global Constraints", "Review Focus" and the section "### Task ${t.n}:" in full. Other tasks' Interfaces blocks tell you the exact names your task consumes or produces; read the ones your task references.
3. ${REPO}/${SPEC} — the sections your task implements (the task names them).
Program context if needed: ${REPO}/${OVERVIEW}. The protocol reference is the fork checkout at ~/src/fluxer-soundboard (read-only; never modify it).
Rust toolchain: 1.98.1 via rustup (rust-toolchain.toml pins it). Always export CARGO_TARGET_DIR=~/src/fluxer-native-target/<basename of your worktree> (one target dir per worktree, e.g. .../voice-7 or .../vreview-7; a shared dir serves stale binaries with another worktree's paths baked in) before cargo commands, and delete that target dir when you remove the worktree. Where code already merged on origin/voice differs from the plan's Interfaces blocks (the Foundation code is the base you extend: read the modules you touch before writing), the merged code is the source of truth: read it and build against it. Never use git push --force or --force-with-lease (it is denied); to pick up voice, merge origin/voice into your branch and push normally.
Forgejo API: tools/fj.sh inside your worktree (the main checkout at ${REPO} is on main and does not have it). Never print, log or paste the token. Never push to main. Never merge your own branch. Never touch the live Fluxer server or the fork repo.
Do NOT wait for Forgejo CI runs (no Monitor, no sleep loops, no polling of actions/tasks): local "cargo xtask ci" is your gate; the integrator checks the remote runners. The moment your steps are done, call the StructuredOutput tool with the JSON requested — never end with prose and never wait for an event.
Your final message is parsed by a program: return only the structured output requested.`

const depBranches = (t) => t.deps.map(d => results[d] && results[d].impl && results[d].impl.branch).filter(Boolean)
const stackNote = (t) => depBranches(t).length ? `STACKED BRANCHES: the orchestrator merges reviewed PRs into voice, but some tasks you depend on may not be on origin/voice yet. They live on these reviewed branches: ${depBranches(t).map(b => 'origin/' + b).join(', ')}. Right after creating your worktree from origin/voice, run "git merge --no-edit" for each of them (mechanical conflicts only: Cargo.toml, Cargo.lock, deny.toml, README sections, xtask dispatcher — keep both sides), run cargo xtask ci to confirm the base is green, and note "git rev-parse HEAD" as base_sha BEFORE writing any of your own code. In the PR body add a line "Stacked on: <those branches>"; the PR still targets voice.` : 'Your dependencies are all on origin/voice; base_sha is the origin/voice commit you branched from.'

const implPrompt = (t) => `${common(t)}
${stackNote(t)}
ROLE: implementer for Task ${t.n} (${t.slug}).
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/voice-${t.n} -b voice-${t.n}-${t.slug} origin/voice (if the worktree already exists from an earlier attempt, reuse it and continue from its state, including uncommitted files; its local branch may be named voice/${t.n}-${t.slug} — keep it). The REMOTE branch is always named voice-${t.n}-${t.slug} (a remote "voice/..." name cannot exist next to the branch "voice").
- Work ONLY inside ${WT}/voice-${t.n}. Follow the task's steps literally: write the failing tests first, run them and see them fail, implement, run them and see them pass, commit after each step with the message the plan gives (commit body: "Refs #<issue>" — the issue number is on the "**Issue:**" line under your task heading in the plan). Use the exact names, signatures and values in the task's Interfaces block — other agents are building against them concurrently.
- Stay inside the task's Files list; if you must touch another crate to compile, keep the change minimal and explain it in notes.
- Before finishing: FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci must pass in your worktree (the Linux runner sets that variable; that step also compiles doctests marked ignore, so mark illustrative doc snippets as text). Push the branch: git push -u origin HEAD:voice-${t.n}-${t.slug}.
- Open a PR to base "voice" with tools/fj.sh: POST /repos/charles/fluxer-native/pulls with title "Voice ${t.n}: <name> (#<issue>)", body = what you built, how you tested it, deviations from the plan, then a blank line, then "Closes #<issue>", then the attribution line from CLAUDE.md.
- If something needs Charles (a secret, a design decision the plan does not settle), open an issue labelled "question", do what you can without it, and return blocked=true with the blocker. Found an unrelated bug? Open a "bug" issue, do not fix it here.
Return JSON: branch (exactly the remote branch name voice-${t.n}-${t.slug}, nothing else), worktree, issue (number or null), pr_index (number or null), ci_green, blocked, blocker, base_sha, notes (at most 10 lines: what was done, deviations, anything the reviewer should look at).`

const reviewPrompt = (t, impl) => `${common(t)}
ROLE: independent reviewer for Task ${t.n} (${t.slug}). You did not write this code; read it cold. The implementer's notes (do not trust them, verify): ${JSON.stringify(impl.notes)}.
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/vreview-${t.n} origin/${impl.branch} (reuse if present). Review ONLY this task's own changes: the output of "git diff ${impl.base_sha || 'origin/voice'}..origin/${impl.branch}" in that worktree (the branch may be stacked on other tasks' reviewed branches; their code is not yours to review, but your task must work with it).
- Check, in this order: (1) every test the plan's steps name exists and asserts what the plan says, with the spec's exact values; (2) every name/signature in the task's Interfaces block exists exactly as written (other tasks depend on them); (3) the Global Constraints and crate invariants (flaxative-core has no iced/wgpu/winit/reqwest/tokio-tungstenite; flaxative-ui has no I/O except the sanctioned ImageLoader; server data cannot panic the client; no secrets or tokens in code or fixtures); (4) the Review Focus item that belongs to this task, if any; (5) run "cargo xtask ci" yourself in the review worktree and record the result.
- Post your findings as ONE comment on the PR (POST /repos/charles/fluxer-native/issues/${impl.pr_index != null ? impl.pr_index : '<pr index>'}/comments) with severity per finding and a verdict line; if the PR index is unknown, find it via GET /repos/charles/fluxer-native/pulls?state=open and the branch name.
- Remove your review worktree when done: git worktree remove ${WT}/vreview-${t.n} --force.
A finding is "blocking" only if it would break another task's interface, violate an invariant, lose or corrupt user data, leak a secret, or leave ci red. Style preferences are not findings.
Return JSON: approved (true only with zero blocking findings and ci green), findings[], summary (at most 5 lines).`

const fixPrompt = (t, impl, review, round) => `${common(t)}
ROLE: implementer fixing review findings for Task ${t.n} (${t.slug}), round ${round}.
Worktree ${impl.worktree}, branch ${impl.branch} (recreate the worktree from origin/${impl.branch} if it is missing). Blocking findings to address:
${JSON.stringify(review.findings.filter(f => f.severity === 'blocking'), null, 2)}
Minor findings (fix if cheap, otherwise open a "follow-up" issue referencing the PR):
${JSON.stringify(review.findings.filter(f => f.severity !== 'blocking'), null, 2)}
Fix with tests first where a finding is a behaviour bug, keep cargo xtask ci green, commit ("fix: ... Refs #<issue>"), push, and reply on the PR with one comment listing what changed per finding. Do not argue with a finding in the return value; if a finding is wrong, say why in the PR comment and leave the code.
Return JSON: branch, worktree, issue, pr_index, ci_green, blocked, blocker, base_sha (unchanged: ${impl.base_sha || ''}), notes.`

const integratePrompt = (t, impl) => `${common(t)}
ROLE: finalizer for Task ${t.n} (${t.slug}); the reviewer approved branch ${impl.branch} (PR #${impl.pr_index}).
You do NOT merge anything into voice or main, by API or by git: merging PRs is done by the orchestrator, not by you. Your job is to leave the PR verifiably ready.
Steps, in ${impl.worktree} (recreate it from origin/${impl.branch} if missing):
- git fetch origin. If origin/voice has commits the branch lacks, git merge --no-edit origin/voice (mechanical conflicts only — keep both sides; anything semantic: abort, open a "question" issue, return merged=false).
- Run cargo xtask ci; it must pass. git push origin HEAD:${impl.branch} (plain push) if anything changed.
- Remote CI: GET /repos/charles/fluxer-native/actions/tasks?limit=100 and find the runs whose head_sha is the branch head. If runs are pending, WAIT IN THE FOREGROUND: one Bash command looping every 30 s for up to 9 minutes until all runs for that sha finished, repeated up to 5 times. Both "Linux (x86_64)" and "Windows (x64)" must be success; on a mechanical failure (formatting, line endings, missing system package in ci.yaml) fix, push and re-check once; otherwise return merged=false with the failure.
- Add the label "ready-to-merge" to the PR: POST /repos/charles/fluxer-native/issues/${impl.pr_index}/labels with {"labels":["ready-to-merge"]}.
- Keep the worktree and branch (later tasks stack on the branch); delete only its target dir under ~/src/fluxer-native-target/ to free disk.
Return JSON: merged (true means "reviewed, CI green on both runners, labelled ready-to-merge" — NOT that it was merged), voice_sha (the branch head sha), notes.`

// Model per role. No agent runs on the session model (Fable): implementers, fixers and
// reviewers run on Opus, the mechanical finalizer on Sonnet. Charles asked for this on
// 2026-11-11 to keep usage down.
const implModel = (t) => ({ model: 'opus' })
const REVIEW_MODEL = { model: 'opus' }
const FINAL_MODEL = { model: 'sonnet', effort: 'medium' }
const DONE = (args && args.done) || []
const APPROVED = (args && args.approved) || {}
// args.ready: map task -> branch for tasks already reviewed, CI-green and labelled ready-to-merge.
const READY = (args && args.ready) || {}
const results = {}
const done = {}

async function runTask(t) {
  await Promise.all(t.deps.map(d => done[d]))
  if (READY[t.n]) { results[t.n] = { merged: true, notes: 'ready-to-merge before this run', impl: { branch: READY[t.n] } }; return results[t.n] }
  if (DONE.includes(t.n)) { results[t.n] = { merged: true, notes: 'already merged before this run' }; return results[t.n] }
  const failedDep = t.deps.find(d => !results[d] || !results[d].merged)
  if (failedDep !== undefined) {
    log(`Task ${t.n} skipped: dependency Task ${failedDep} did not integrate`)
    results[t.n] = { merged: false, skipped: true, reason: `dependency ${failedDep} not integrated` }
    return results[t.n]
  }
  if (APPROVED[t.n]) {
    const impl0 = APPROVED[t.n]
    log(`Task ${t.n} (${t.slug}): already approved, integrating`)
    const integ0 = await agent(integratePrompt(t, impl0), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA, ...FINAL_MODEL })
    results[t.n] = { ...(integ0 || { merged: false, voice_sha: '', notes: 'integrator died' }), impl: impl0 }
    log(`Task ${t.n}: ${results[t.n].merged ? 'merged into voice' : 'NOT merged — ' + results[t.n].notes}`)
    return results[t.n]
  }
  log(`Task ${t.n} (${t.slug}): implementing`)
  let impl = await agent(implPrompt(t), { label: `impl:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA, ...implModel(t) })
  if (!impl) impl = await agent(implPrompt(t), { label: `impl-retry:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA, ...implModel(t) })
  if (!impl) { results[t.n] = { merged: false, reason: 'implementer died twice' }; return results[t.n] }
  if (impl.blocked) log(`Task ${t.n} reports a blocker: ${impl.blocker}`)

  let review = null
  for (let round = 1; round <= 3; round++) {
    review = await agent(reviewPrompt(t, impl), { label: `review:${t.n}-${t.slug}-r${round}`, phase: 'Review', schema: REVIEW_SCHEMA, ...REVIEW_MODEL })
    if (!review) { review = { approved: false, findings: [], summary: 'reviewer died' }; break }
    if (review.approved) break
    if (round === 3) break
    log(`Task ${t.n}: ${review.findings.filter(f => f.severity === 'blocking').length} blocking finding(s), fix round ${round}`)
    const fixed = await agent(fixPrompt(t, impl, review, round), { label: `fix:${t.n}-${t.slug}-r${round}`, phase: 'Fix', schema: IMPL_SCHEMA, ...implModel(t) })
    if (fixed) impl = fixed
  }
  if (!review.approved) {
    log(`Task ${t.n} NOT approved after review rounds: ${review.summary}`)
    results[t.n] = { merged: false, impl, review, reason: 'not approved' }
    return results[t.n]
  }
  const integ = await agent(integratePrompt(t, impl), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA, ...FINAL_MODEL })
  results[t.n] = { ...(integ || { merged: false, voice_sha: '', notes: 'integrator died' }), impl, review }
  log(`Task ${t.n}: ${results[t.n].merged ? 'ready (reviewed, CI green, awaiting Charles to merge)' : 'NOT ready — ' + results[t.n].notes}`)
  return results[t.n]
}

for (const t of TASKS) done[t.n] = runTask(t)
await Promise.all(Object.values(done))

const summary = TASKS.map(t => ({ task: t.n, slug: t.slug, merged: !!(results[t.n] && results[t.n].merged), blocked: !!(results[t.n] && results[t.n].impl && results[t.n].impl.blocked), issue: results[t.n] && results[t.n].impl ? results[t.n].impl.issue : null, notes: results[t.n] ? (results[t.n].notes || results[t.n].reason || '') : '' }))
return { summary, merged: summary.filter(s => s.merged).length, total: TASKS.length }