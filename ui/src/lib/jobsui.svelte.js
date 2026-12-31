// The jobs panel in its two places: floating in the corner, or, while it's small, its one line
// docked in a page's bottom bar (a page without one keeps the small line floating).

const saved = typeof localStorage !== "undefined" && localStorage.getItem("sf-jobs-min") === "1";

export const jobsUi = $state({
  /** small: just one line */
  min: saved,
  /** pages showing a bottom bar that holds the line now */
  docks: 0,
  /** finished jobs closed, or gone after a few seconds */
  hidden: new Set(),
  /** running ones whose bytes stopped moving: for how many seconds, by id */
  still: {},
});

// The app only tells of changes: that nothing moves any more is noticed here (Jobs.svelte asks
// every second).
const moved = {};
export function watchStill(jobs) {
  const still = {};
  for (const j of jobs) {
    if (j.done || j.waiting) {
      delete moved[j.id];
      continue;
    }
    if (moved[j.id]?.bytes !== j.done_bytes) moved[j.id] = { bytes: j.done_bytes, at: Date.now() };
    const secs = Math.floor((Date.now() - moved[j.id].at) / 1000);
    if (secs >= 8 && j.done_bytes < j.total_bytes) still[j.id] = secs;
  }
  if (JSON.stringify(still) !== JSON.stringify(jobsUi.still)) jobsUi.still = still;
}

export function toggleJobs() {
  jobsUi.min = !jobsUi.min;
  try {
    localStorage.setItem("sf-jobs-min", jobsUi.min ? "1" : "0");
  } catch {}
}

/** A page with a bottom bar holds the small line (call in onMount; what it returns undoes it). */
export function dock() {
  jobsUi.docks++;
  return () => jobsUi.docks--;
}

/** What the panel shows: running and just-finished jobs as cards; the ones waiting their turn. */
export function shownJobs(jobs) {
  return {
    visible: jobs.filter((j) => !j.waiting && !jobsUi.hidden.has(j.id) && !(j.done && j.error === "stopped before it started")).slice(-5),
    line: jobs.filter((j) => j.waiting && !j.done),
  };
}
