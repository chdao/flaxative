export const meta = {
  name: 'fluxer-native-textchat',
  description: 'Implement the 35-task Text chat plan (sub-project 4) of fluxer-native with implementer, reviewer and finalizer agents following the plan dependency graph',
  phases: [
    { title: 'Implement', detail: 'one fresh agent per plan task, in its own worktree and task branch' },
    { title: 'Review', detail: 'cold-read of the diff against the plan task and spec; posts findings on the PR' },
    { title: 'Fix', detail: 'implementer addresses blocking findings (max 2 rounds)' },
    { title: 'Integrate', detail: 'merge origin/textchat in, re-run local ci, label ready-to-merge (never merges)' },
  ],
}

const REPO = '~/src/fluxer-native'
const WT = '~/src/fluxer-native-wt'
const PLAN = 'docs/superpowers/plans/2026-11-12-textchat.md'
const SPEC = 'docs/superpowers/specs/2026-11-12-fluxer-native-textchat-design.md'
const OVERVIEW = 'docs/superpowers/specs/2026-11-11-fluxer-native-program-overview.md'
const SPIKES = 'docs/superpowers/research/2026-11-12-textchat-spikes.md'
// Integration branch, cut by the orchestrator (from origin/screenshare, or main once screen share is merged) before the first run.
const BASE = 'textchat'

// Issue numbers: milestone "Text chat" (#251–#285).
const TASKS = [
  { n: 1, issue: 251, slug: 'proto-message-content', deps: [] },
  { n: 2, issue: 252, slug: 'proto-chat-requests-events', deps: [1] },
  { n: 3, issue: 253, slug: 'proto-expressions-threads-prefs', deps: [1] },
  { n: 4, issue: 254, slug: 'emoji-crate', deps: [] },
  { n: 5, issue: 255, slug: 'api-messages-uploads', deps: [2] },
  { n: 6, issue: 256, slug: 'api-chat-endpoints', deps: [2, 3] },
  { n: 7, issue: 257, slug: 'platform-files-clipboard', deps: [] },
  { n: 8, issue: 258, slug: 'ui-inline-flow-emoji', deps: [4, 7] },
  { n: 9, issue: 259, slug: 'ui-code-highlighting', deps: [] },
  { n: 10, issue: 260, slug: 'core-chat-ports', deps: [1, 2, 3, 4] },
  { n: 11, issue: 261, slug: 'core-composer', deps: [10] },
  { n: 12, issue: 262, slug: 'core-uploads', deps: [10] },
  { n: 13, issue: 263, slug: 'core-reactions', deps: [10] },
  { n: 14, issue: 264, slug: 'core-expressions', deps: [10] },
  { n: 15, issue: 265, slug: 'core-message-actions', deps: [10] },
  { n: 16, issue: 266, slug: 'core-navigation-read', deps: [10] },
  { n: 17, issue: 267, slug: 'core-search', deps: [10] },
  { n: 18, issue: 268, slug: 'core-threads', deps: [10] },
  { n: 19, issue: 269, slug: 'core-dms-settings', deps: [10] },
  { n: 20, issue: 270, slug: 'devserver-textchat', deps: [2, 3] },
  { n: 21, issue: 271, slug: 'app-textchat-runtime', deps: [5, 6, 7, 12, 20] },
  { n: 22, issue: 272, slug: 'ui-attachments-media', deps: [8, 16] },
  { n: 23, issue: 273, slug: 'ui-embeds', deps: [8, 10] },
  { n: 24, issue: 274, slug: 'ui-message-row', deps: [8, 13, 15] },
  { n: 25, issue: 275, slug: 'ui-composer', deps: [8, 11, 14] },
  { n: 26, issue: 276, slug: 'ui-upload-tray', deps: [12, 25] },
  { n: 27, issue: 277, slug: 'ui-expression-picker', deps: [8, 14, 25] },
  { n: 28, issue: 278, slug: 'ui-gif-picker', deps: [27] },
  { n: 29, issue: 279, slug: 'ui-message-actions', deps: [13, 15, 24, 27] },
  { n: 30, issue: 280, slug: 'ui-search-pins-inbox', deps: [15, 17, 24] },
  { n: 31, issue: 281, slug: 'ui-threads', deps: [18, 24] },
  { n: 32, issue: 282, slug: 'ui-dms', deps: [19] },
  { n: 33, issue: 283, slug: 'ui-message-list-settings', deps: [16, 19] },
  { n: 34, issue: 284, slug: 'parity-screenshots', deps: [9, 22, 23, 26, 28, 29, 30, 31, 32, 33, 43, 44, 45, 46, 47, 48] },
  { n: 35, issue: 285, slug: 'acceptance', deps: [21, 34, 42] },
  // Phase 5, channel types (spec §18, added 2026-11-12). Issues not created yet.
  { n: 36, issue: 321, slug: 'proto-channel-types', deps: [3] },
  { n: 37, issue: 322, slug: 'api-channel-types', deps: [5, 6, 36] },
  { n: 38, issue: 323, slug: 'core-channel-routing', deps: [10, 18, 19, 36] },
  { n: 39, issue: 324, slug: 'core-forums', deps: [11, 12, 13, 18, 38] },
  { n: 40, issue: 325, slug: 'core-announcements-thread-admin', deps: [15, 18, 38] },
  { n: 41, issue: 326, slug: 'devserver-channel-types', deps: [20, 36] },
  { n: 42, issue: 327, slug: 'app-channel-types-runtime', deps: [21, 37, 38, 41] },
  { n: 43, issue: 328, slug: 'ui-sidebar-links-notes', deps: [23, 31, 32, 38] },
  { n: 44, issue: 329, slug: 'ui-thread-view', deps: [24, 25, 31, 40] },
  { n: 45, issue: 330, slug: 'ui-forum-view', deps: [22, 24, 31, 39] },
  { n: 46, issue: 331, slug: 'ui-forum-composer', deps: [25, 26, 27, 45] },
  { n: 47, issue: 332, slug: 'ui-media-channel', deps: [22, 45] },
  { n: 48, issue: 333, slug: 'ui-announcements', deps: [29, 40] },
  // Audio devices and PipeWire (added 2026-11-12; #220, #233, #225). Independent of text chat;
  // not part of Task 35's acceptance. Issues not created yet.
  { n: 49, issue: 339, slug: 'capture-audio-targets', deps: [] },
  { n: 50, issue: 340, slug: 'core-stream-audio-sources', deps: [] },
  { n: 51, issue: 341, slug: 'audio-pipewire-devices', deps: [] },
  { n: 52, issue: 342, slug: 'app-audio-devices-runtime', deps: [49, 50, 51] },
  { n: 53, issue: 343, slug: 'ui-audio-sources-menu', deps: [50] },
  // Stereo stream audio (added 2026-11-12, #223): independent of text chat.
  { n: 54, issue: 354, slug: 'livekit-stereo-audio', deps: [] },
  // Soundboard and entrance sounds (added 2026-11-12, high priority; #138-#141, #92, #142's
  // entrance items). Independent of text chat except 14 and 21. Issues not created yet.
  { n: 55, issue: 384, slug: 'proto-api-entrance-library', deps: [] },
  { n: 56, issue: 385, slug: 'core-soundboard-parity', deps: [] },
  { n: 57, issue: 386, slug: 'core-entrance-library', deps: [55, 56] },
  { n: 58, issue: 387, slug: 'audio-sound-edit', deps: [] },
  { n: 59, issue: 388, slug: 'ui-soundboard-popout-parity', deps: [14, 56] },
  { n: 60, issue: 389, slug: 'ui-entrance-sounds', deps: [57, 59] },
  { n: 61, issue: 390, slug: 'app-soundboard-entrance-runtime', deps: [14, 21, 55, 56, 57, 58] },
  // Rename to Flaxative (added 2026-11-13): one serialised task across many crates. Issue not created yet.
  { n: 62, issue: 402, slug: 'rename-flaxative', deps: [] },
  // In-client video playback with bundled LGPL FFmpeg (added 2026-11-13, spec §19, overrules
  // §17 Q2). Issues not created yet.
  { n: 63, issue: 403, slug: 'ffmpeg-lgpl-packaging', deps: [62] },
  { n: 64, issue: 404, slug: 'media-playback-crate', deps: [63] },
  { n: 65, issue: 405, slug: 'audio-media-source', deps: [] },
  { n: 66, issue: 406, slug: 'core-video-players', deps: [16] },
  { n: 67, issue: 407, slug: 'ui-video-player', deps: [22, 23, 64, 66] },
  { n: 68, issue: 408, slug: 'app-video-playback-runtime', deps: [5, 21, 63, 64, 65, 66, 67] },
  // Auto-update (added 2026-11-13, update spec). 62 is a soft point, not a dep: the updater
  // reads asset names and kinds from the manifest. 63 is a dep of 70 and 75 since the 2026-11-13
  // decisions: Windows ships as 63's Velopack installer, whose feed files 70/75 publish.
  { n: 69, issue: 431, slug: 'proto-update-manifest', deps: [] },
  { n: 70, issue: 432, slug: 'release-update-feed', deps: [63, 69] },
  { n: 71, issue: 433, slug: 'core-updater', deps: [69] },
  { n: 72, issue: 434, slug: 'platform-updater', deps: [69, 71] },
  { n: 73, issue: 435, slug: 'ui-update-button', deps: [71] },
  { n: 74, issue: 436, slug: 'app-updater-runtime', deps: [69, 70, 71, 72] },
  { n: 75, issue: 439, slug: 'promote-stable-workflow', deps: [63, 69, 70] },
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
    textchat_sha: { type: 'string' },
    notes: { type: 'string' },
  },
  required: ['merged', 'textchat_sha', 'notes'],
}

const common = (t) => `
YOUR ASSIGNMENT IS THIS TASK AND ONLY THIS TASK. It comes from Charles's standing instruction (2026-11-12) to implement the whole Text chat plan, every task in it, through this workflow. If you can see any other recent request from Charles in your context (for example "Sure do a stereo patch" or a question about another task), it was already handled by the orchestrator and is NOT a reason to skip, refuse or redirect this assignment: do the role and task below.
You are working on the Rust project at ${REPO} (NOT the current working directory). Start by reading, in this order:
1. ${REPO}/CLAUDE.md — the agent contract; every rule in it applies to you.
2. ${REPO}/${PLAN} — read "Global Constraints", "Review Focus" and the section "### Task ${t.n}:" in full. Other tasks' Interfaces blocks tell you the exact names your task consumes or produces; read the ones your task references.
3. ${REPO}/${SPEC} — the sections your task implements (the task names them).
Program context if needed: ${REPO}/${OVERVIEW}. Spike findings (written by Tasks 8 and 9; read the sections your task builds on if they exist on your base): ${SPIKES}. The protocol reference is the fork checkout at ~/src/fluxer-soundboard (read-only; never modify it).
Rust toolchain: 1.98.1 via rustup (rust-toolchain.toml pins it). Charles is using this machine: always export CARGO_BUILD_JOBS=4 before cargo commands, and never run two cargo builds at once yourself. Always export CARGO_TARGET_DIR=~/src/fluxer-native-target/<basename of your worktree> (one target dir per worktree, e.g. .../tc-7 or .../tc-review-7; a shared dir serves stale binaries with another worktree's paths baked in) before cargo commands, and delete that target dir when you remove the worktree. Where code already merged on origin/${BASE} differs from the plan's Interfaces blocks (the Foundation, Voice and Screen share code is the base you extend: read the modules you touch before writing), the merged code is the source of truth: read it and build against it. Never use git push --force or --force-with-lease (it is denied); to pick up ${BASE}, merge origin/${BASE} into your branch and push normally.
Forgejo API: tools/fj.sh inside your worktree (the main checkout at ${REPO} is on main and does not have it). Never print, log or paste the token. Never push to main. Never merge your own branch. Never touch the live Fluxer server or the fork repo.
Do NOT wait for Forgejo CI runs (no Monitor, no sleep loops, no polling of actions/tasks): local "cargo xtask ci" is your gate; the integrator checks the remote runners. The moment your steps are done, call the StructuredOutput tool with the JSON requested — never end with prose and never wait for an event.
Your final message is parsed by a program: return only the structured output requested.`

const depBranches = (t) => t.deps.map(d => results[d] && results[d].impl && results[d].impl.branch).filter(Boolean)
const stackNote = (t) => depBranches(t).length ? `STACKED BRANCHES: the orchestrator merges reviewed PRs into ${BASE}, but some tasks you depend on may not be on origin/${BASE} yet. They live on these reviewed branches: ${depBranches(t).map(b => 'origin/' + b).join(', ')}. Right after creating your worktree from origin/${BASE}, run "git merge --no-edit" for each of them (mechanical conflicts only: Cargo.toml, Cargo.lock, deny.toml, README sections, xtask dispatcher — keep both sides), run cargo xtask ci to confirm the base is green, and note "git rev-parse HEAD" as base_sha BEFORE writing any of your own code. In the PR body add a line "Stacked on: <those branches>"; the PR still targets ${BASE}.` : `Your dependencies are all on origin/${BASE}; base_sha is the origin/${BASE} commit you branched from.`

const implPrompt = (t) => `${common(t)}
${stackNote(t)}
ROLE: implementer for Task ${t.n} (${t.slug}), issue #${t.issue}.
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/tc-${t.n} -b textchat-${t.n}-${t.slug} origin/${BASE} (if the worktree already exists from an earlier attempt, reuse it and continue from its state, including uncommitted files). The REMOTE branch is always named textchat-${t.n}-${t.slug} (a remote "textchat/..." name cannot exist next to the branch "textchat").
- Work ONLY inside ${WT}/tc-${t.n}. Follow the task's steps literally: write the failing tests first, run them and see them fail, implement, run them and see them pass, commit after each step with the message the plan gives (commit body: "Refs #${t.issue}" — the same number is on the "**Issue:**" line under your task heading in the plan; if they differ, the plan wins and you say so in notes). Use the exact names, signatures and values in the task's Interfaces block — other agents are building against them concurrently.
- Stay inside the task's Files list; if you must touch another crate to compile, keep the change minimal and explain it in notes.
- Spike tasks (8, 9) and real-desktop tests: write your findings into ${SPIKES} (your section only). Tests that need a real display, clipboard or file dialog run only with FLUXER_DESKTOP_TESTS=1 and are not part of cargo xtask ci; run them yourself if this machine can (it has a Wayland desktop session), say in the PR which ones ran and on what, and never let CI depend on them. If a spike hits the fallback the plan names, build the fallback, say so in the PR and open a "follow-up" issue; that is not a blocker. Fixtures for new events and endpoints must be shaped like the server source the spec cites (field names, optional vs nullable, nesting); name that file and line in the fixture's commit message.
- Before finishing: FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci must pass in your worktree (the Linux runner sets that variable; that step also compiles doctests marked ignore, so mark illustrative doc snippets as text). Push the branch: git push -u origin HEAD:textchat-${t.n}-${t.slug}.
- Open a PR to base "${BASE}" with tools/fj.sh: POST /repos/charles/fluxer-native/pulls with title "Text chat ${t.n}: <name> (#${t.issue})", body = what you built, how you tested it, deviations from the plan, then a blank line, then "Closes #${t.issue}", then the attribution line from CLAUDE.md.
- If something needs Charles (a secret, a design decision the plan does not settle), open an issue labelled "question", do what you can without it, and return blocked=true with the blocker. Found an unrelated bug? Open a "bug" issue, do not fix it here.
Return JSON: branch (exactly the remote branch name textchat-${t.n}-${t.slug}, nothing else), worktree, issue (number or null), pr_index (number or null), ci_green, blocked, blocker, base_sha, notes (at most 10 lines: what was done, deviations, anything the reviewer should look at).`

const reviewPrompt = (t, impl) => `${common(t)}
ROLE: independent reviewer for Task ${t.n} (${t.slug}). You did not write this code; read it cold. The implementer's notes (do not trust them, verify): ${JSON.stringify(impl.notes)}.
Steps:
- cd ${REPO} && git fetch origin && git worktree add ${WT}/tc-review-${t.n} origin/${impl.branch} (reuse if present). Review ONLY this task's own changes: the output of "git diff ${impl.base_sha || 'origin/' + BASE}..origin/${impl.branch}" in that worktree (the branch may be stacked on other tasks' reviewed branches; their code is not yours to review, but your task must work with it).
- Check, in this order: (1) every test the plan's steps name exists and asserts what the plan says, with the spec's exact values; (2) every name/signature in the task's Interfaces block exists exactly as written (other tasks depend on them); (3) the Global Constraints and crate invariants (flaxative-core has no iced/wgpu/winit/reqwest/tokio-tungstenite, depends on nothing new but flaxative-emoji, and never holds file bytes, clipboard images or upload URLs; flaxative-ui has no I/O except the sanctioned ImageLoader, the injected Dialogs/ClipboardImages traits called through Task::perform, and reading flaxative_video::FrameBus; flaxative-emoji has no I/O; every new fixture is shaped like the server source the spec cites, not like the Discord API; synced preferences round-trip byte for byte; server data cannot panic the client; no secrets, upload URLs, signed URLs or file paths in code, fixtures, logs or --record output); (4) the Review Focus item that belongs to this task, if any; (5) run "cargo xtask ci" yourself in the review worktree and record the result.
- Post your findings as ONE comment on the PR (POST /repos/charles/fluxer-native/issues/${impl.pr_index != null ? impl.pr_index : '<pr index>'}/comments) with severity per finding and a verdict line; if the PR index is unknown, find it via GET /repos/charles/fluxer-native/pulls?state=open and the branch name.
- Remove your review worktree when done: git worktree remove ${WT}/tc-review-${t.n} --force.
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
You do NOT merge anything into ${BASE} or main, by API or by git: merging PRs is done by the orchestrator, not by you. Your job is to leave the PR verifiably ready.
Steps, in ${impl.worktree} (recreate it from origin/${impl.branch} if missing):
- git fetch origin. If origin/${BASE} has commits the branch lacks, git merge --no-edit origin/${BASE} (mechanical conflicts only — keep both sides; anything semantic: abort, open a "question" issue, return merged=false).
- Run cargo xtask ci; it must pass. git push origin HEAD:${impl.branch} (plain push) if anything changed.
- Remote CI: none. Since 2026-11-12 the runners only build the integration branches after the orchestrator merges, so do NOT wait for or look up Forgejo runs for this branch: the local FLUXER_SCREENSHOT_TESTS=1 cargo xtask ci above is the gate. If this task changes Windows-only code that the Linux build does not compile, say so in notes so the orchestrator watches the Windows run after merging.
- Add the label "ready-to-merge" to the PR: POST /repos/charles/fluxer-native/issues/${impl.pr_index}/labels with {"labels":["ready-to-merge"]}.
- Keep the worktree and branch (later tasks stack on the branch); delete only its target dir under ~/src/fluxer-native-target/ to free disk.
Return JSON: merged (true means "reviewed, local cargo xtask ci green, labelled ready-to-merge" — NOT that it was merged), textchat_sha (the branch head sha), notes.`

// Model per role, exactly as in voice.js. No agent runs on the session model (Fable):
// implementers, fixers and reviewers run on Opus, the mechanical finalizer on Sonnet.
// Charles asked for this on 2026-11-11 to keep usage down.
const implModel = (t) => ({ model: 'opus' })
const REVIEW_MODEL = { model: 'opus' }
const FINAL_MODEL = { model: 'sonnet', effort: 'medium' }
const DONE = (args && args.done) || []
const APPROVED = (args && args.approved) || {}
// args.ready: map task -> branch for tasks already reviewed, CI-green and labelled ready-to-merge.
const READY = (args && args.ready) || {}
const results = {}
const done = {}

// At most MAX_ACTIVE agents run at once (Charles needs the CPU, 2026-11-12).
const MAX_ACTIVE = (args && args.maxActive) || 3
let active = 0
const waiters = []
async function acquire() { if (active < MAX_ACTIVE) { active++; return } await new Promise(r => waiters.push(r)) }
function release() { const next = waiters.shift(); if (next) next(); else active-- }
async function limited(prompt, opts) { await acquire(); try { return await agent(prompt, opts) } finally { release() } }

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
    const integ0 = await limited(integratePrompt(t, impl0), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA, ...FINAL_MODEL })
    results[t.n] = { ...(integ0 || { merged: false, textchat_sha: '', notes: 'integrator died' }), impl: impl0 }
    log(`Task ${t.n}: ${results[t.n].merged ? 'ready (reviewed, CI green, awaiting the orchestrator to merge)' : 'NOT ready — ' + results[t.n].notes}`)
    return results[t.n]
  }
  log(`Task ${t.n} (${t.slug}): implementing`)
  let impl = await limited(implPrompt(t), { label: `impl:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA, ...implModel(t) })
  if (!impl) impl = await limited(implPrompt(t), { label: `impl-retry:${t.n}-${t.slug}`, phase: 'Implement', schema: IMPL_SCHEMA, ...implModel(t) })
  if (!impl) { results[t.n] = { merged: false, reason: 'implementer died twice' }; return results[t.n] }
  if (impl.blocked) log(`Task ${t.n} reports a blocker: ${impl.blocker}`)

  let review = null
  for (let round = 1; round <= 3; round++) {
    review = await limited(reviewPrompt(t, impl), { label: `review:${t.n}-${t.slug}-r${round}`, phase: 'Review', schema: REVIEW_SCHEMA, ...REVIEW_MODEL })
    if (!review) { review = { approved: false, findings: [], summary: 'reviewer died' }; break }
    if (review.approved) break
    if (round === 3) break
    log(`Task ${t.n}: ${review.findings.filter(f => f.severity === 'blocking').length} blocking finding(s), fix round ${round}`)
    const fixed = await limited(fixPrompt(t, impl, review, round), { label: `fix:${t.n}-${t.slug}-r${round}`, phase: 'Fix', schema: IMPL_SCHEMA, ...implModel(t) })
    if (fixed) impl = fixed
  }
  if (!review.approved) {
    log(`Task ${t.n} NOT approved after review rounds: ${review.summary}`)
    results[t.n] = { merged: false, impl, review, reason: 'not approved' }
    return results[t.n]
  }
  const integ = await limited(integratePrompt(t, impl), { label: `integrate:${t.n}-${t.slug}`, phase: 'Integrate', schema: INTEGRATE_SCHEMA, ...FINAL_MODEL })
  results[t.n] = { ...(integ || { merged: false, textchat_sha: '', notes: 'integrator died' }), impl, review }
  log(`Task ${t.n}: ${results[t.n].merged ? 'ready (reviewed, CI green, awaiting the orchestrator to merge)' : 'NOT ready — ' + results[t.n].notes}`)
  return results[t.n]
}

// Every task's promise exists before any task waits on it: Tasks 34 and 35 depend on later-numbered tasks (36-48).
const settle = {}
for (const t of TASKS) done[t.n] = new Promise(r => { settle[t.n] = r })
for (const t of TASKS) runTask(t).then(r => settle[t.n](r), e => { results[t.n] = { merged: false, reason: String(e) }; settle[t.n](results[t.n]) })
await Promise.all(Object.values(done))

const summary = TASKS.map(t => ({ task: t.n, slug: t.slug, merged: !!(results[t.n] && results[t.n].merged), blocked: !!(results[t.n] && results[t.n].impl && results[t.n].impl.blocked), issue: t.issue, notes: results[t.n] ? (results[t.n].notes || results[t.n].reason || '') : '' }))
return { summary, merged: summary.filter(s => s.merged).length, total: TASKS.length }