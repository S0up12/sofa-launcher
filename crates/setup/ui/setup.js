// sofa setup: one screen whose state moves ready -> installing -> done (or failed).
// Pad (Gamepad API: the agent is not there yet to read it), keyboard and mouse all work.
// Focus is state (`focus`), shown by the .focused class, never DOM focus.

const tauri = window.__TAURI__;
const invoke = tauri
  ? tauri.core.invoke
  : async (cmd) => {
      // Browser preview: answers that walk through every state.
      console.info("setup (preview):", cmd);
      const update = location.hash === "#update";
      if (cmd === "info") return { version: "0.1.0", installed: update, payload: true, update };
      if (cmd === "install") return new Promise((r) => setTimeout(() => r({ result: "done" }), 4000));
    };

const $ = (id) => document.getElementById(id);
let info = { version: "", installed: false, payload: true, update: false };
/** After an update, sofa starts by itself once the disc has come to rest. */
const RESTART_MS = 1600;
/** Dutch (nl.js)? As sofa was set when it is updating, else as Windows. */
let dutch = navigator.language.startsWith("nl");
/** `text` in the language in use, English where there is no Dutch, its {names} filled in. */
const tr = (text, values = {}) =>
  ((dutch && NL[text]) || text).replace(/\{(\w+)\}/g, (all, name) => values[name] ?? all);
let state = "ready";
let note = "";
let buttons = [];
let focus = 0;
/** "playstation" or "xbox": which glyphs the hints show (keys until a pad is used). */
let pad = null;

function render() {
  const version = info.version;
  const screens = {
    ready: {
      title: info.installed ? tr("Update sofa") : tr("Install sofa"),
      body: info.installed
        ? tr("Version {version}. Your library, settings and pairings stay as they are.", { version })
        : tr("Version {version}. Turns this PC into a console: controller wake, PIN sign-in, TV on and off.", { version }),
      buttons: [
        { label: info.installed ? tr("Update") : tr("Install"), run: doInstall },
        // The updater closed sofa: leaving must not leave the PC without it.
        info.update ? { label: tr("Start sofa"), run: start } : { label: tr("Cancel"), run: close },
      ],
    },
    installing: {
      title: info.installed ? tr("Updating…") : tr("Installing…"),
      // The controller cannot answer Windows' permission prompt.
      body: info.update
        ? tr("Windows asks for permission first: choose Yes with the mouse, or press Alt+Y.")
        : tr("This takes a few seconds."),
      buttons: [],
    },
    done: info.update
      ? { title: tr("sofa {version} is ready", { version }), body: tr("Starting sofa…"), buttons: [] }
      : {
          title: tr("sofa is ready"),
          body: tr("The PIN pad and controller drivers are set up too."),
          buttons: [
            { label: tr("Start sofa"), run: start },
            { label: tr("Close"), run: close },
          ],
        },
    failed: {
      title: tr("Setup did not finish"),
      body: tr("Nothing was changed that sofa needs to run."),
      buttons: [
        { label: tr("Try again"), run: doInstall },
        info.update ? { label: tr("Start sofa"), run: start } : { label: tr("Close"), run: close },
      ],
    },
  };
  const s = screens[state];
  document.documentElement.lang = dutch ? "nl" : "en";
  $("x").ariaLabel = tr("Close");
  $("title").textContent = s.title;
  $("body").textContent = s.body;
  $("note").textContent = note;
  buttons = s.buttons;
  focus = Math.min(focus, Math.max(0, buttons.length - 1));
  const row = $("row");
  row.replaceChildren(
    ...buttons.map((b, i) => {
      const el = document.createElement("button");
      el.className = "btn" + (i === focus ? " focused" : "");
      el.textContent = b.label;
      el.tabIndex = -1;
      el.onmousemove = () => focus !== i && setFocus(i);
      el.onclick = () => b.run();
      return el;
    }),
  );
  hints();
}

function restyle() {
  [...$("row").children].forEach((el, i) => el.classList.toggle("focused", i === focus));
}

function setFocus(i) {
  focus = i;
  restyle();
}

function show(next, message = "") {
  state = next;
  note = message;
  focus = 0;
  const text = $("text");
  text.classList.remove("fade");
  void text.offsetWidth;
  text.classList.add("fade");
  render();
  spinTo(next === "installing" ? 1 : 0);
}

function hints() {
  const footer = $("hints");
  if (!buttons.length) return footer.replaceChildren();
  const [a, b] = pad === "playstation" ? ["✕", "○"] : pad ? ["A", "B"] : ["Enter", "Esc"];
  footer.innerHTML = "";
  for (const [key, label] of [[a, tr("Select")], [b, info.update ? tr("Start sofa") : tr("Close")]]) {
    const span = document.createElement("span");
    const k = document.createElement("kbd");
    k.textContent = key;
    span.append(k, label);
    footer.append(span);
  }
}

async function doInstall() {
  if (state === "installing") return;
  show("installing");
  const outcome = await invoke("install");
  if (outcome.result === "done") {
    info.installed = true;
    show("done");
    if (info.update) setTimeout(start, RESTART_MS);
  } else if (outcome.result === "declined") {
    show(
      "ready",
      info.update
        ? tr("Windows asks for permission: choose Yes with the mouse, or press Alt+Y on a keyboard.")
        : tr("Windows needs your permission to install. Choose Yes when it asks."),
    );
  } else {
    show("failed", tr(outcome.detail.text, outcome.detail));
  }
}

/** `start` runs once: a timer and a key press may both ask for it. */
let starting = false;
async function start() {
  if (starting) return;
  starting = true;
  try {
    await invoke("start");
  } catch (e) {
    starting = false;
    note = tr("Could not start sofa: {problem}", { problem: String(e) });
    render();
  }
}

function close() {
  if (state === "installing") return;
  // The updater closed sofa: leaving starts it again.
  if (info.update) start();
  else invoke("close");
}

function act(nav) {
  if (nav === "left") setFocus(Math.max(0, focus - 1));
  else if (nav === "right") setFocus(Math.min(buttons.length - 1, focus + 1));
  else if (nav === "accept") buttons[focus]?.run();
  else if (nav === "back") close();
}

// --- The disc: spins up while installing, then brakes evenly to rest with its label
// upright (like sofa's launch disc). Degrees, not wrapped, so the stop point is ahead. ---
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
/** Turns per second while installing, and the hardest it brakes (degrees per second²). */
const SPIN = 1.5;
const BRAKE = 320;
let angle = 0;
/** Degrees per second. */
let speed = 0;
let spinning = false;
/** Set while braking: where it stops and how hard it brakes to land there. */
let stopAt = 0;
let brake = 0;
let last = 0;
let raf = 0;
function spinTo(turns) {
  spinning = !reduced && turns > 0;
  if (!spinning && speed > 0) {
    // The next upright position it can reach braking at most BRAKE.
    stopAt = Math.ceil((angle + (speed * speed) / (2 * BRAKE)) / 360) * 360;
    brake = (speed * speed) / (2 * (stopAt - angle));
  }
  if (!raf) raf = requestAnimationFrame(turn);
}
function turn(now) {
  const dt = last ? Math.min(0.1, (now - last) / 1000) : 0;
  last = now;
  if (spinning) speed += (SPIN * 360 - speed) * (1 - Math.exp(-1.5 * dt));
  else speed -= brake * dt;
  angle += Math.max(0, speed) * dt;
  if (!spinning && (speed <= 0 || angle >= stopAt)) {
    angle = speed = 0;
    raf = last = 0;
    $("disc").style.transform = "";
    return;
  }
  $("disc").style.transform = `rotate(${angle % 360}deg)`;
  raf = requestAnimationFrame(turn);
}

// --- Input ---
const KEYS = { ArrowLeft: "left", ArrowRight: "right", Enter: "accept", " ": "accept", Escape: "back" };
addEventListener("keydown", (e) => {
  const nav = KEYS[e.key];
  if (!nav) return;
  e.preventDefault();
  if (pad) {
    pad = null;
    hints();
  }
  act(nav);
});
addEventListener("mousemove", () => document.body.classList.remove("nocursor"));
$("x").onclick = close;

// Standard mapping: 0 A/✕, 1 B/○, 14/15 D-pad left/right; left stick with repeat.
const held = new Map();
const REPEAT_MS = 220;
function pollPads(now) {
  for (const gp of navigator.getGamepads()) {
    if (!gp) continue;
    const x = gp.axes[0] ?? 0;
    const press = {
      accept: gp.buttons[0]?.pressed,
      back: gp.buttons[1]?.pressed,
      left: gp.buttons[14]?.pressed || x < -0.6,
      right: gp.buttons[15]?.pressed || x > 0.6,
    };
    for (const [nav, down] of Object.entries(press)) {
      const key = gp.index + nav;
      if (!down) {
        held.delete(key);
        continue;
      }
      const since = held.get(key);
      const repeat = nav === "left" || nav === "right";
      if (since === undefined || (repeat && now - since > REPEAT_MS)) {
        held.set(key, now);
        const style = /dualsense|dualshock|054c|playstation|wireless controller/i.test(gp.id) ? "playstation" : "xbox";
        if (pad !== style) {
          pad = style;
          hints();
        }
        document.body.classList.add("nocursor");
        act(nav);
      }
    }
  }
  requestAnimationFrame(pollPads);
}
requestAnimationFrame(pollPads);

invoke("info").then((i) => {
  info = i;
  if (info.lang) dutch = info.lang === "nl";
  if (!info.payload) {
    state = "failed";
    note = tr("This build of the setup has no installer inside.");
  }
  render();
  if (info.update && info.payload) doInstall();
});
render();
