// Wait for the GitHub mirror's CI on a commit, and end as it did.
//
// Usage: node scripts/wait-for-github.mjs COMMIT [MINUTES]
//
// The Windows and package checks run only there. This is how a pull request on
// Forgejo comes to depend on them. The mirror is public, so it asks without a
// token, which GitHub allows 60 times an hour from one address: hence one
// question a minute, and an error is a reason to ask again and not to fail.
const [commit, minutes = "40"] = process.argv.slice(2);
if (!/^[0-9a-f]{40}$/.test(commit ?? "") || !(Number(minutes) > 0)) {
  console.error("usage: wait-for-github.mjs COMMIT [MINUTES]");
  process.exit(2);
}

const runsUrl = `https://api.github.com/repos/pjrobot/desk-gate/actions/workflows/ci.yml/runs?head_sha=${commit}`;
const deadline = Date.now() + Number(minutes) * 60_000;
let said = "";
const say = (words) => {
  if (words !== said) console.log(words);
  said = words;
};

async function look() {
  const answer = await fetch(runsUrl, {
    headers: { accept: "application/vnd.github+json", "user-agent": "desk-gate-ci" },
    signal: AbortSignal.timeout(30_000),
  });
  if (!answer.ok) throw new Error(`GitHub answered ${answer.status}`);
  return (await answer.json()).workflow_runs;
}

for (;;) {
  try {
    const runs = await look();
    // One that passed is enough: a commit can have been run more than once.
    const passed = runs.find((run) => run.conclusion === "success");
    if (passed) {
      console.log(`passed: ${passed.html_url}`);
      process.exit(0);
    }
    const going = runs.find((run) => run.status !== "completed");
    if (runs.length > 0 && !going) {
      console.error(`${runs[0].conclusion}: ${runs[0].html_url}`);
      console.error("Once it passes there (it can be run again), run this job again.");
      process.exit(1);
    }
    say(going ? `${going.status}: ${going.html_url}` : "GitHub has no run for this commit yet");
  } catch (error) {
    say(`asking again: ${error.message}`);
  }
  if (Date.now() + 60_000 > deadline) {
    console.error(`GitHub's CI has not finished after ${minutes} minutes`);
    process.exit(1);
  }
  await new Promise((resolve) => setTimeout(resolve, 60_000));
}
