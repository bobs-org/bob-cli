// Generates tests/fixtures/task_recur/rule_vectors.json from Tasks 8.7.0's
// own Recurrence. Expected dates are never hand-authored: they come out of
// Recurrence.fromText + next() run against the real source files at tag 8.7.0.
//
// Usage:
//   node tests/fixtures/task_recur/generator/generate.mjs --tasks <checkout> [--out <vectors>]
//   TZ=America/New_York node tests/fixtures/task_recur/generator/generate.mjs \
//     --tasks /path/to/obsidian-tasks
//
// The checkout must be at tag 8.7.0 (`git describe --tags` is recorded in the
// output). Needs node + network (installs pinned rrule/moment/esbuild into a
// temp dir). Run with TZ=America/New_York; the TZ is recorded in the output
// and must match, since Tasks resolves dates in the local zone.
import { execSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const flag = (name) => {
    const i = args.indexOf(name);
    return i === -1 ? null : args[i + 1];
};

const tasksCheckout = flag('--tasks');
if (!tasksCheckout) {
    console.error('usage: generate.mjs --tasks <obsidian-tasks checkout at tag 8.7.0> [--out <rule_vectors.json>]');
    process.exit(1);
}
const outPath = flag('--out') ?? path.join(here, '..', 'rule_vectors.json');
const casesPath = path.join(here, 'cases.json');

const tag = execSync('git describe --tags', { cwd: tasksCheckout, encoding: 'utf8' }).trim();
if (tag !== '8.7.0') {
    console.error(`refusing: checkout is at ${tag}, need 8.7.0`);
    process.exit(1);
}

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'recur-gen-'));
console.log(`work dir: ${tmp}`);
execSync('npm init -y', { cwd: tmp, stdio: 'pipe' });
execSync('npm install --no-audit --no-fund rrule@2.8.1 moment@2.30.1 esbuild@0.28.1', {
    cwd: tmp,
    stdio: 'inherit',
});
const rruleVer = JSON.parse(fs.readFileSync(path.join(tmp, 'node_modules', 'rrule', 'package.json'), 'utf8')).version;
const momentVer = JSON.parse(fs.readFileSync(path.join(tmp, 'node_modules', 'moment', 'package.json'), 'utf8')).version;

const rec = path.join(tasksCheckout, 'src', 'Task', 'Recurrence.ts');
const occ = path.join(tasksCheckout, 'src', 'Task', 'Occurrence.ts');
for (const p of [rec, occ]) {
    if (!fs.existsSync(p)) {
        console.error(`missing Tasks source: ${p}`);
        process.exit(1);
    }
}
const bundle = path.join(tmp, 'driver.cjs');
execSync(
    `./node_modules/.bin/esbuild ${JSON.stringify(path.join(here, 'driver.ts'))} --bundle --platform=node --format=cjs --outfile=${JSON.stringify(bundle)}` +
        ` --alias:Task/Recurrence=${rec} --alias:Task/Occurrence=${occ}` +
        ` --alias:DateTime/DateTools=${path.join(here, 'stubs', 'datetime.ts')}` +
        ` --alias:Config/Settings=${path.join(here, 'stubs', 'settings.ts')}` +
        ` --alias:rrule=${path.join(tmp, 'node_modules', 'rrule', 'dist', 'es5', 'rrule.js')}` +
        ` --alias:moment=${path.join(tmp, 'node_modules', 'moment', 'moment.js')}` +
        ` --tsconfig-raw='{"compilerOptions":{}}' --log-level=error`,
    { cwd: tmp, stdio: 'inherit' },
);

const raw = execSync(`node ${JSON.stringify(bundle)} ${JSON.stringify(casesPath)}`, {
    encoding: 'utf8',
    env: { ...process.env, TZ: 'America/New_York' },
});
const computed = JSON.parse(raw);
const inputs = JSON.parse(fs.readFileSync(casesPath, 'utf8')).cases;
if (computed.length !== inputs.length) throw new Error('case count mismatch');

const cases = inputs.map((c, i) => {
    const got = computed[i];
    if (got.name !== c.name) throw new Error(`order mismatch at ${i}`);
    const entry = { ...c, tasks: got.tasks };
    if (got.tasks === 'NEXT') entry.expected = got.result;
    else if (got.tasks === 'UPCOMING') entry.expected_runs = got.runs;
    else if (got.tasks === 'FAST_FORWARD') entry.expected = got.result;
    else if (got.tasks === 'PARSES') entry.tasks_next = got.next;
    // UNPARSEABLE refusal cases carry no Tasks output; bob_expects stands (Bob-owned grammar).
    return entry;
});

const vectors = {
    schema_version: 1,
    generated_by: {
        tasks_tag: tag,
        tasks_sources: ['src/Task/Recurrence.ts', 'src/Task/Occurrence.ts'],
        rrule: rruleVer,
        moment: momentVer,
        esbuild: '0.28.1',
        tz: 'America/New_York',
        date: new Date().toISOString().slice(0, 10),
        command: `TZ=America/New_York node tests/fixtures/task_recur/generator/generate.mjs --tasks <obsidian-tasks@$tag>`,
    },
    cases,
};
fs.writeFileSync(outPath, JSON.stringify(vectors, null, 2) + '\n');
console.log(`wrote ${outPath} (${cases.length} cases)`);
