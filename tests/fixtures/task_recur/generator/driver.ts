// Driver: computes expected dates with Tasks 8.7.0's own Recurrence.
// Bundled by generate.mjs against the real Recurrence.ts / Occurrence.ts
// from the obsidian-tasks checkout at tag 8.7.0. Reads cases on argv[2]
// (JSON file path), prints results on stdout (JSON array).
import moment from 'moment';
// @ts-ignore - resolved by the bundler to the real Tasks source
import { Recurrence } from 'Task/Recurrence';
// @ts-ignore - resolved by the bundler to the real Tasks source
import { Occurrence } from 'Task/Occurrence';
import fs from 'node:fs';

(globalThis as any).window = { moment };

const m = (d: string | null) => (d ? moment(d).startOf('day') : null);
const f = (x: any) => (x ? x.format('YYYY-MM-DD') : null);
const snap = (o: any) =>
    o ? { start: f(o.startDate), scheduled: f(o.scheduledDate), due: f(o.dueDate) } : null;

const cases: any[] = JSON.parse(fs.readFileSync(process.argv[2], 'utf8')).cases;
const out: any[] = [];
for (const c of cases) {
    const occ = new Occurrence({ startDate: m(c.start), scheduledDate: m(c.scheduled), dueDate: m(c.due) });
    const r: any = Recurrence.fromText({ recurrenceRuleText: c.rule, occurrence: occ });
    if (!r) {
        out.push({ name: c.name, tasks: 'UNPARSEABLE' });
        continue;
    }
    if (c.kind === 'refusal') {
        const next = r.next(moment(c.gesture).startOf('day'));
        out.push({ name: c.name, tasks: 'PARSES', next: snap(next) });
        continue;
    }
    if (c.kind === 'upcoming') {
        const runs: any[] = [];
        let cur = occ;
        let gesture = moment(c.gesture).startOf('day');
        const whenDone = /when done$/i.test(c.rule);
        for (let i = 0; i < c.n; i++) {
            const rr: any = Recurrence.fromText({ recurrenceRuleText: c.rule, occurrence: cur });
            const next = rr ? rr.next(gesture) : null;
            const s = snap(next);
            if (!s) break;
            runs.push(s);
            if (whenDone) {
                const ref = s.due ?? s.scheduled ?? s.start;
                gesture = moment(ref).startOf('day');
            }
            cur = new Occurrence({ startDate: m(s.start), scheduledDate: m(s.scheduled), dueDate: m(s.due) });
        }
        out.push({ name: c.name, tasks: 'UPCOMING', runs });
        continue;
    }
    if (c.kind === 'fast_forward') {
        const whenDone = /when done$/i.test(c.rule);
        if (whenDone) {
            const next = r.next(moment(c.day).startOf('day'));
            out.push({ name: c.name, tasks: 'FAST_FORWARD', result: snap(next) });
            continue;
        }
        let cur = occ;
        let steps = 0;
        for (;;) {
            const rr: any = Recurrence.fromText({ recurrenceRuleText: c.rule, occurrence: cur });
            const next = rr ? rr.next(moment(c.gesture).startOf('day')) : null;
            const s = snap(next);
            if (!s) {
                out.push({ name: c.name, tasks: 'FAST_FORWARD', result: null });
                break;
            }
            const ref = s.due ?? s.scheduled ?? s.start;
            steps += 1;
            if (ref === null || ref > c.day || steps > 5000) {
                out.push({ name: c.name, tasks: 'FAST_FORWARD', result: s, steps });
                break;
            }
            cur = new Occurrence({ startDate: m(s.start), scheduledDate: m(s.scheduled), dueDate: m(s.due) });
        }
        continue;
    }
    const next = r.next(moment(c.gesture).startOf('day'));
    out.push({ name: c.name, tasks: 'NEXT', result: snap(next) });
}
console.log(JSON.stringify(out));
