// Only imported by the desktop-bench build after tree shaking. Never collect arguments or errors.
export const calls: { name: string; startMs: number; durationMs?: number; failed?: boolean }[] = [];
export async function measure<T>(name: string, run: () => Promise<T>): Promise<T> {
  const sample: (typeof calls)[number] = { name, startMs: performance.now() };
  calls.push(sample);
  try {
    return await run();
  } catch (error) {
    sample.failed = true;
    throw error;
  } finally {
    sample.durationMs = performance.now() - sample.startMs;
  }
}
