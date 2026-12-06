export const meta = {
  name: 'fluxer-native-foundation',
  description: 'Implement the 26-task Foundation plan of fluxer-native with implementer, reviewer and integrator agents following the plan dependency graph',
  phases: [
    { title: 'Implement', detail: 'one fresh agent per plan task, in its own worktree and task branch' },
    { title: 'Review', detail: 'cold-read of the diff against the plan task and spec; posts findings on the PR' },
    { title: 'Fix', detail: 'implementer addresses blocking findings (max 2 rounds)' },
    { title: 'Integrate', detail: 'rebase on foundation, re-run ci, merge into the foundation branch' },
  ],
}

const REPO = '~/src/fluxer-native'
const WT = '~/src/fluxer-native-wt'
const PLAN = 'docs/superpowers/plans/2026-11-11-foundation.md'
const SPEC = 'docs/superpowers/specs/2026-11-11-fluxer-native-foundation-design.md'
const OVERVIEW = 'docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md'

const TASKS = [
  { n: 1, slug: 'workspace-scaffold', deps: [] },
  { n: 2, slug: 'proto-primitives', deps: [1] },
  { n: 3, slug: 'proto-rest-models', deps: [2] },
  { n: 4, slug: 'proto-gateway-events', deps: [2] },
  { n: 5, slug: 'openapi-vendor-contract', deps: [3] },
  { n: 6, slug: 'api-client', deps: [3] },
  { n: 7, slug: 'gateway-machine-transport', deps: [4] },
  { n: 8, slug: 'core-store-session', deps: [3, 4] },
  { n: 9, slug: 'core-guilds-channels', deps: [8] },
  { n: 10, slug: 'core-messages-readstate', deps: [8] },
  { n: 11, slug: 'core-presence-ui', deps: [8] },
  { n: 12, slug: 'platform-persistence', deps: [9, 10, 11] },
  { n: 13, slug: 'devserver', deps: [6, 7] },
  { n: 14, slug: 'app-runtime', deps: [6, 7, 12, 13] },
  { n: 15, slug: 'status-api', deps: [1] },
  { n: 16, slug: 'ui-theme-fonts-icons', deps: [1] },
  { n: 17, slug: 'ui-shell-login', deps: [16, 14] },
  { n: 18, slug: 'ui-main-layout', deps: [17, 9, 10, 11] },
  { n: 19, slug: 'ui-rich-text', deps: [16] },
  { n: 20, slug: 'ui-message-list-composer', deps: [18, 19, 21, 10] },
  { n: 21, slug: 'ui-avatar-image-cache', deps: [16, 8] },
  { n: 22, slug: 'ui-settings-parity', deps: [18, 15, 12] },
  { n: 23, slug: 'notifications', deps: [10, 12, 14] },
  { n: 24, slug: 'screenshot-tests', deps: [20, 22] },
  { n: 25, slug: 'packaging-release', deps: [14, 24] },
  { n: 26, slug: 'acceptance', deps: [23, 25] },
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
    foundation_sha: { type: 'string' },
    notes: { type: 'string' },
  },
  required: ['merged', 'foundation_sha', 'notes'],
}

const common = (t) => `
You are working on the Rust project at ${REPO} (NOT the current working directory). Start by reading, in this order:
1. ${REPO}/CLAUDE.md — the agent contract; every rule in it applies to you.
2. ${REPO}/${PLAN} — read "Global Constraints", "Review Focus" and the section "### Task ${t.n}:" in full. Other tasks' Interfaces blocks tell you the exact names your task consumes or produces; read the ones your task references.
3. ${REPO}/${SPEC} — the sections your task implements (the task names them).
Program context if needed: ${REPO}/${OVERVIEW}. The protocol reference is the fork checkout at ~/src/fluxer-soundboard (read-only; never modify it).
Rust toolchain: 1.98.1 via rustup (rust-toolchain.toml pins it). Always export CARGO_TARGET_DIR=~/src/fluxer-native-target/<basename of your worktree> (one target dir per worktree, e.g. .../task-7 or .../review-7; a shared dir serves stale binaries with another worktree's paths baked in) before cargo commands, and delete that target dir when you remove the worktree. Where code already merged on origin/foundation differs from the plan's Interfaces blocks (e.g. boxed GatewayEvent variants, GuildReadyData.properties being Option<Guild>, fallible Timestamp constructors), the merged code is the source of truth: read it and build against it. Never use git push --force or --force-with-lease (it is denied); to pick up foundation, merge origin/foundation into your branch and push normally.
Forgejo API: tools/fj.sh inside your worktree (the main checkout at ${REPO} is on main and does not have it) (after Task 1 exists). Never print, log or paste the token. Never push to main. Never merge your own branch. Never touch the live Fluxer server or the fork repo.
Do NOT wait for Forgejo CI runs (no Monitor, no sleep loops, no polling of actions/tasks): local "cargo xtask ci" is your gate; the integrator checks the remote runners. The moment your steps are done, call the StructuredOutput tool with the JSON requested — never end with prose and never wait for an event.
Your final message is parsed by a program: return only the structured output requested.`

const depBranches = (t) => t.deps.map(d => results[d] && results[d].impl && results[d].impl.branch).filter(Boolean)
const stackNote = (t) => depBranches(t).length ? `STACKED BRANCHES: PR merges into foundation are reserved for Charles, so the tasks you depend on are NOT on origin/foundation yet. They live on these reviewed branches: ${depBranches(t).map(b => 'origin/' + b).join(', ')}. Right after creating your worktree from origin/foundation, run "git merge --no-edit" for each of them (mechanical conflicts only: Cargo.toml, Cargo.lock, deny.toml, README sections, xtask dispatcher — keep both sides), run cargo xtask ci to confirm the base is green, and note "git rev-parse HEAD" as base_sha BEFORE writing any of your own code. In the PR body add a line "Stacked on: <those branches>"; the PR still targets foundation.` : 'Your dependencies are all on origin/foundation; base_sha is the origin/foundation commit you branched from.'

const implPrompt = (t) => `${common(t)}
${stackNote(t)}
ROLE: implementer for Task ${t.n} (${t.slug}).
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/task-${t.n} -b task/${t.n}-${t.slug} origin/foundation (if the worktree or branch already exists from an earlier attempt, reuse it and continue from its state).
- Work ONLY inside ${WT}/task-${t.n}. Follow the task's steps literally: write the failing tests first, run them and see them fail, implement, run them and see them pass, commit after each step with the message the plan gives (commit body: "Refs #<issue>" once the issue number is known; Task 1 creates the issues). Use the exact names, signatures and values in the task's Interfaces block — other agents are building against them concurrently.
- Stay inside the task's Files list; if you must touch another crate to compile, keep the change minimal and explain it in notes.
- Before finishing: FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci must pass in your worktree (the Linux runner sets that variable; that step also compiles doctests marked ignore, so mark illustrative doc snippets as text) (for Task 1, it must pass after you create it). Push the branch: git push -u origin task/${t.n}-${t.slug}.
- Open a PR to base "foundation" with tools/fj.sh: POST /repos/charles/fluxer-native/pulls with title "Task ${t.n}: <name> (#<issue>)", body = what you built, how you tested it, deviations from the plan, then a blank line, then "Closes #<issue>", then the attribution line from CLAUDE.md. (Task 1: create the issues in Step 7 first, then open your own PR referencing your own task's issue.)
- If something needs Charles (a secret, a design decision the plan does not settle), open an issue labelled "question", do what you can without it, and return blocked=true with the blocker. Found an unrelated bug? Open a "bug" issue, do not fix it here.
Return JSON: branch, worktree, issue (number or null), pr_index (number or null), ci_green, blocked, blocker, base_sha, notes (at most 10 lines: what was done, deviations, anything the reviewer should look at).`

const reviewPrompt = (t, impl) => `${common(t)}
ROLE: independent reviewer for Task ${t.n} (${t.slug}). You did not write this code; read it cold. The implementer's notes (do not trust them, verify): ${JSON.stringify(impl.notes)}.
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/review-${t.n} origin/${impl.branch} (reuse if present). Review ONLY this task's own changes: the output of "git diff ${impl.base_sha || 'origin/foundation'}..origin/${impl.branch}" in that worktree (the branch may be stacked on other tasks' reviewed branches; their code is not yours to review, but your task must work with it).
- Check, in this order: (1) every test the plan's steps name exists and asserts what the plan says, with the spec's exact values; (2) every name/signature in the task's Interfaces block exists exactly as written (other tasks depend on them); (3) the Global Constraints and crate invariants (flaxative-core has no iced/wgpu/winit/reqwest/tokio-tungstenite; flaxative-ui has no I/O except the sanctioned ImageLoader; server data cannot panic the client; no secrets or tokens in code or fixtures); (4) the Review Focus item that belongs to this task, if any; (5) run "cargo xtask ci" yourself in the review worktree and record the result.
- Post your findings as ONE comment on the PR (POST /repos/charles/fluxer-native/issues/${impl.pr_index != null ? impl.pr_index : '<pr index>'}/comments) with severity per finding and a verdict line; if the PR index is unknown, find it via GET /repos/charles/fluxer-native/pulls?state=open and the branch name.
- Remove your review worktree when done: git worktree remove ${WT}/review-${t.n} --force.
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
You do NOT merge anything into foundation or main, by API or by git: merging PRs is reserved for Charles. Your job is to leave the PR verifiably ready.
Steps, in ${impl.worktree} (recreate it from origin/${impl.branch} if missing):
- git fetch origin. If origin/foundation has commits the branch lacks, git merge --no-edit origin/foundation (mechanical conflicts only — keep both sides; anything semantic: abort, open a "question" issue, return merged=false).
- Run cargo xtask ci; it must pass. git push origin ${impl.branch} (plain push) if anything changed.
- Remote CI: GET /repos/charles/fluxer-native/actions/tasks?limit=100 and find the runs whose head_sha is the branch head. If runs are pending, WAIT IN THE FOREGROUND: one Bash command looping every 30 s for up to 9 minutes until all runs for that sha finished, repeated up to 5 times. Both "Linux (x86_64)" and "Windows (x64)" must be success; on a mechanical failure (formatting, line endings, missing system package in ci.yaml) fix, push and re-check once; otherwise return merged=false with the failure.
- Add the label "ready-to-merge" to the PR: POST /repos/charles/fluxer-native/issues/${impl.pr_index}/labels with {"labels":["ready-to-merge"]}.
- Keep the worktree and branch (later tasks stack on the branch); delete only its target dir under ~/src/fluxer-native-target/ to free disk.
Return JSON: merged (true means "reviewed, CI green on both runners, labelled ready-to-merge" — NOT that it was merged), foundation_sha (the branch head sha), notes.`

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
    const integ0 = await agent(integratePrompt(t, impl0), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA })
    results[t.n] = { ...(integ0 || { merged: false, foundation_sha: '', notes: 'integrator died' }), impl: impl0 }
    log(`Task ${t.n}: ${results[t.n].merged ? 'merged into foundation' : 'NOT merged — ' + results[t.n].notes}`)
    return results[t.n]
  }
  log(`Task ${t.n} (${t.slug}): implementing`)
  let impl = await agent(implPrompt(t), { label: `impl:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA })
  if (!impl) impl = await agent(implPrompt(t), { label: `impl-retry:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA })
  if (!impl) { results[t.n] = { merged: false, reason: 'implementer died twice' }; return results[t.n] }
  if (impl.blocked) log(`Task ${t.n} reports a blocker: ${impl.blocker}`)

  let review = null
  for (let round = 1; round <= 3; round++) {
    review = await agent(reviewPrompt(t, impl), { label: `review:${t.n}-${t.slug}-r${round}`, phase: 'Review', schema: REVIEW_SCHEMA })
    if (!review) { review = { approved: false, findings: [], summary: 'reviewer died' }; break }
    if (review.approved) break
    if (round === 3) break
    log(`Task ${t.n}: ${review.findings.filter(f => f.severity === 'blocking').length} blocking finding(s), fix round ${round}`)
    const fixed = await agent(fixPrompt(t, impl, review, round), { label: `fix:${t.n}-${t.slug}-r${round}`, phase: 'Fix', schema: IMPL_SCHEMA })
    if (fixed) impl = fixed
  }
  if (!review.approved) {
    log(`Task ${t.n} NOT approved after review rounds: ${review.summary}`)
    results[t.n] = { merged: false, impl, review, reason: 'not approved' }
    return results[t.n]
  }
  const integ = await agent(integratePrompt(t, impl), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA })
  results[t.n] = { ...(integ || { merged: false, foundation_sha: '', notes: 'integrator died' }), impl, review }
  log(`Task ${t.n}: ${results[t.n].merged ? 'ready (reviewed, CI green, awaiting Charles to merge)' : 'NOT ready — ' + results[t.n].notes}`)
  return results[t.n]
}

for (const t of TASKS) done[t.n] = runTask(t)
await Promise.all(Object.values(done))

const summary = TASKS.map(t => ({ task: t.n, slug: t.slug, merged: !!(results[t.n] && results[t.n].merged), blocked: !!(results[t.n] && results[t.n].impl && results[t.n].impl.blocked), issue: results[t.n] && results[t.n].impl ? results[t.n].impl.issue : null, notes: results[t.n] ? (results[t.n].notes || results[t.n].reason || '') : '' }))
return { summary, merged: summary.filter(s => s.merged).length, total: TASKS.length }