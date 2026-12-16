// Minimal stand-in for Tasks' Config/Settings. Bob's vault runs with
// removeScheduledDateOnRecurrence: false (verified against the installed
// data.json), so the due > scheduled > start reference priority holds.
export function getSettings() {
    return { removeScheduledDateOnRecurrence: false };
}
export function updateSettings(s: any) {
    return s;
}
