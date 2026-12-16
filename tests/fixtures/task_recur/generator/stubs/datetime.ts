import type moment from 'moment';
// Minimal stand-in for Tasks' DateTools.compareByDate. Probe inputs are all
// valid dates, where Tasks' comparison equals day-granularity ordering.
export function compareByDate(a: any, b: any): -1 | 0 | 1 {
    if (a !== null && b === null) return -1;
    if (a === null && b !== null) return 1;
    if (!(a !== null && b !== null)) return 0;
    if (a.isSame(b, 'day')) return 0;
    return a.isBefore(b, 'day') ? -1 : 1;
}
