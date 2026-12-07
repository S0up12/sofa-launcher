// Plays a Steam store trailer: a static DASH manifest of numbered fMP4 H.264 chunks (the
// store serves no plain video files). A few lines of Media Source Extensions instead of a
// DASH library: one video quality, no audio (the trailer runs muted behind the details),
// chunks fetched in order and appended.
// ponytail: only the manifest shape Steam uses (SegmentTemplate with $Number$, fixed
// duration); anything else just does not play.

/** Most trailers open on a rating card and logos: start a fifth of the way in, at most
 *  this many seconds. */
const SKIP_MAX = 12;

/** Play `manifest` in `video` (muted, looping), in the quality nearest `height`. Returns a
 *  stop function. */
export function playTrailer(video: HTMLVideoElement, manifest: string, height: number): () => void {
  const abort = new AbortController();
  const source = new MediaSource();
  const url = URL.createObjectURL(source);
  video.src = url;
  source.addEventListener(
    "sourceopen",
    () => void feed(source, video, manifest, height, abort.signal).catch(() => {}),
    { once: true },
  );
  return () => {
    abort.abort();
    video.removeAttribute("src");
    video.load();
    URL.revokeObjectURL(url);
  };
}

async function feed(source: MediaSource, video: HTMLVideoElement, manifest: string, height: number, signal: AbortSignal) {
  const get = async (url: string) => {
    const r = await fetch(url, { signal });
    if (!r.ok) throw new Error(`${r.status} ${url}`);
    return r;
  };
  const mpd = new DOMParser().parseFromString(await (await get(manifest)).text(), "application/xml");
  const reps = [...mpd.querySelectorAll('AdaptationSet[contentType="video"] > Representation')];
  const rep = reps.sort((a, b) => off(a, height) - off(b, height))[0];
  const template = rep?.querySelector("SegmentTemplate") ?? rep?.parentElement?.querySelector("SegmentTemplate");
  if (!rep || !template) return;
  const mime = `${rep.getAttribute("mimeType") ?? "video/mp4"}; codecs="${rep.getAttribute("codecs")}"`;
  if (!MediaSource.isTypeSupported(mime)) return;

  const total = seconds(mpd.documentElement.getAttribute("mediaPresentationDuration"));
  const each = Number(template.getAttribute("duration")) / Number(template.getAttribute("timescale") ?? 1);
  const count = Math.ceil(total / each - 1e-6);
  if (!(count > 0)) return;
  // Whole chunks skipped, keeping at least two; the rest is shifted to start at 0, so the
  // loop goes back to where it started.
  const skip = Math.min(Math.floor(Math.min(SKIP_MAX, total / 5) / each), Math.max(0, count - 2));
  const first = Number(template.getAttribute("startNumber") ?? 1) + skip;
  const last = first + count - skip;
  const at = (pattern: string, n = 0) =>
    new URL(
      pattern
        .replace("$RepresentationID$", rep.getAttribute("id") ?? "")
        .replace(/\$Number(?:%0(\d+)d)?\$/, (_, width) => String(n).padStart(Number(width ?? 0), "0")),
      manifest,
    ).href;

  const buffer = source.addSourceBuffer(mime);
  const append = (data: ArrayBuffer) =>
    new Promise<void>((done, fail) => {
      buffer.addEventListener("updateend", () => done(), { once: true });
      buffer.addEventListener("error", () => fail(new Error("append failed")), { once: true });
      buffer.appendBuffer(data);
    });
  await append(await (await get(at(template.getAttribute("initialization") ?? ""))).arrayBuffer());
  buffer.timestampOffset = -skip * each;
  for (let n = first; n < last; n++) {
    await append(await (await get(at(template.getAttribute("media") ?? "", n))).arrayBuffer());
    if (n === first) void video.play().catch(() => {});
  }
  source.endOfStream();
}

function off(rep: Element, height: number): number {
  return Math.abs(Number(rep.getAttribute("height")) - height);
}

/** An ISO 8601 duration ("PT1M30.5S") in seconds. */
export function seconds(iso: string | null): number {
  const m = iso?.match(/^PT(?:([\d.]+)H)?(?:([\d.]+)M)?(?:([\d.]+)S)?$/);
  return m ? Number(m[1] ?? 0) * 3600 + Number(m[2] ?? 0) * 60 + Number(m[3] ?? 0) : 0;
}
