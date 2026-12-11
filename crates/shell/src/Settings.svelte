<script lang="ts">
  // Settings menu (Y): Games, Layouts, Screen, Cases, Motion & sound, Controller, Keyboard and System
  // pages, switched with LB/RB. Up/down picks a row, left/right or A changes it. Every
  // change goes to the agent, which checks, applies and saves it and sends the settings back;
  // nothing is kept here. Cases can be set for one layout (its own look over the shared one),
  // and the look saved as named presets.
  import type { Snippet } from "svelte";
  import XIcon from "@lucide/svelte/icons/x";
  import {
    DEFAULT_SETTINGS,
    getAt,
    onDiagnostics,
    onUpdate,
    rescan,
    toAgent,
    type KeyAction,
    type Settings,
    type UpdateState,
  } from "./agent";
  import { keyLabel, tool, type Button, type Tool } from "./glyphs";
  import { LAYOUTS, LAYOUT_LABEL, layoutsOn, pointerMoved, type Layout, type Nav } from "./grid";
  import { VIEWS, VIEW_LABEL } from "./library";

  type Props = {
    settings: Settings;
    scanning: boolean;
    key: Snippet<[Button]>;
    /** App's icon button. */
    icon: Snippet<[Tool]>;
    /** Keyboard and mouse in use: tabs are clicked, so no LB/RB beside them. */
    keys: boolean;
    onclose: () => void;
    /** Ask for a line of text (a preset's name) on the letter board. */
    onenter: (note: string, done: (text: string) => void) => void;
  };
  let { settings, scanning, key, icon, keys, onclose, onenter }: Props = $props();

  type Choice = { value: unknown; label: string };
  type Row = { label: string; note?: string; notice?: boolean } & (
    | { path: string; choices: Choice[] }
    | { path: string; min: number; max: number; step: number; show: (v: number) => string }
    | { value: unknown; choices: Choice[]; set: (v: unknown) => void }
    | { action: string; run: () => void; move?: (dir: 1 | -1) => void }
  );

  /** Diagnostics export: `true` while running, then the zip's path, or `false` if it failed. */
  let exported = $state<boolean | string>();
  $effect(() => onDiagnostics((file) => (exported = file ?? false)));
  const exportLabel = $derived(
    exported === true
      ? "Exporting…"
      : exported === false
        ? "Failed, see the log"
        : exported
          ? "Saved to the Desktop"
          : "Export to Desktop",
  );

  let update = $state<UpdateState>();
  $effect(() => onUpdate((u) => (update = u)));
  const updateRow = $derived<Row>({
    label: "Updates",
    // A dot (here, on its tab and on Settings'' icon) until the new version is installed.
    notice: !!update?.available,
    action: !update
      ? "…"
      : update.busy
        ? "Downloading…"
        : update.available
          ? `Install ${update.available}`
          : `Up to date (${update.current})`,
    run: () => {
      if (update?.available && !update.busy) void toAgent({ type: "install_update" });
    },
    note: update?.problem
      ? `The update failed: ${update.problem}`
      : update?.available
        ? "sofa closes, updates and starts again. Windows asks for permission once: choose Yes with the mouse, or press Alt+Y."
        : "sofa looks for a new version once a day.",
  });

  /** Reset asks for a second press on the same row. */
  let confirmReset = $state(false);

  /** The key being set: the next key pressed becomes it (Escape cancels). */
  let waiting = $state<KeyAction>();
  const KEY_ROWS: [KeyAction, string][] = [
    ["up", "Move up"],
    ["down", "Move down"],
    ["left", "Move left"],
    ["right", "Move right"],
    ["south", "Select / Play"],
    ["east", "Back"],
    ["start", "Favourite"],
    ["select", "Hide"],
    ["rs", "Art"],
    ["west", "Controller mode"],
    ["lb", "Previous: sort, page"],
    ["rb", "Next: hidden games, page"],
    ["ls", "Layout"],
    ["rt", "Search"],
    ["lt", "Installed games"],
    ["north", "Settings / Screenshots"],
  ];
  const NOT_KEYS = new Set(["Shift", "Control", "Alt", "Meta", "CapsLock", "Dead", "Process", "Unidentified"]);

  export function capturing(): boolean {
    return waiting !== undefined;
  }

  /** The key pressed while waiting: it takes the action; the action that had it gets the
   *  old one, so no key does two things. */
  export function capture(raw: string) {
    const a = waiting;
    if (!a || NOT_KEYS.has(raw)) return;
    waiting = undefined;
    if (raw === "Escape") return;
    const key = raw.length === 1 ? raw.toLowerCase() : raw;
    const keys = { ...settings.ui.keys };
    const other = (Object.keys(keys) as KeyAction[]).find((k) => k !== a && keys[k] === key);
    if (other) keys[other] = keys[a];
    keys[a] = key;
    void toAgent({ type: "set_setting", path: "/ui/keys", value: keys });
  }

  const ON_OFF: Choice[] = [
    { value: true, label: "On" },
    { value: false, label: "Off" },
  ];
  /** Another launcher's overlay: left alone, or turned off by sofa. */
  const OVERLAY: Choice[] = [
    { value: false, label: "Leave" },
    { value: true, label: "Off" },
  ];

  /** Cases rows for every layout, or one layout's own look. */
  let scope = $state<"all" | Layout>("all");
  const scopeRow = $derived<Row>({
    label: "Settings for",
    value: scope,
    choices: [{ value: "all", label: "All layouts" }, ...LAYOUTS.map((l) => ({ value: l, label: LAYOUT_LABEL[l] }))],
    set: (v) => (scope = v as typeof scope),
    note: "Each layout can have its own logo size, backlight, reflections and case look",
  });

  const CASE_COLORS: Choice[] = [
    { value: "platform", label: "Platform" },
    { value: "black", label: "Black" },
    { value: "blue", label: "Blue" },
    { value: "green", label: "Green" },
    { value: "red", label: "Red" },
  ];
  const LOGO_SIZES: Choice[] = Array.from({ length: 11 }, (_, i) => ({ value: 50 + i * 10, label: `${50 + i * 10}%` }));
  /** The settings a layout can have its own value of. */
  const LOOK: [keyof Settings["ui"]["layouts"]["wall"], string, Choice[]][] = [
    ["logo_size", "Logo size", LOGO_SIZES],
    ["backlight", "Backlight", ON_OFF],
    ["reflections", "Reflections", ON_OFF],
    ["case_header", "Case header", ON_OFF],
    ["case_color", "Case colour", CASE_COLORS],
    ["glint", "Light sweep", ON_OFF],
  ];

  function layoutRows(l: Layout): Row[] {
    return [
      ...LOOK.map(([k, label, choices]): Row => {
        const shared = choices.find((c) => c.value === settings.ui[k])?.label;
        return {
          label,
          path: `/ui/layouts/${l}/${k}`,
          choices: [{ value: null, label: `Same as all (${shared})` }, ...choices],
          note: `${LAYOUT_LABEL[l]} only. "Same as all" follows the All layouts setting.`,
        };
      }),
      {
        label: "Reset this layout",
        action: "Same as all",
        run: () => void toAgent({ type: "set_setting", path: `/ui/layouts/${l}`, value: Object.fromEntries(LOOK.map(([k]) => [k, null])) }),
      },
    ];
  }

  /** What a preset keeps: the look (Screen, Cases, Motion & sound), with each layout's own. */
  const PRESET_KEYS = [
    "default_view", "default_layout", "hidden_layouts", "hints", "glyphs", "shortcut_badges", "sounds", "volume", "idle_dim", "clock", "wordmark", "game_count", "logo_size", "background_blur",
    "backlight", "reflections", "case_header", "case_color", "case_motion", "disc_animation", "glint", "fades",
    "trailers", "trailer_sound", "detail_screenshots", "layouts",
  ] as const;
  const PRESET_OPS = ["Apply", "Overwrite", "Delete"] as const;
  /** Each preset row's picked operation, and the one waiting for a second press. */
  let presetOp = $state<Record<string, number>>({});
  let confirmPreset = $state<string>();

  function savePreset(name: string) {
    name = name.trim();
    if (!name) return;
    const ui = Object.fromEntries(PRESET_KEYS.map((k) => [k, $state.snapshot(settings.ui[k])]));
    const presets = [...$state.snapshot(settings.ui.presets).filter((p) => p.name !== name), { name, ui }];
    void toAgent({ type: "set_setting", path: "/ui/presets", value: presets });
  }

  function presetRows(): Row[] {
    return [
      ...settings.ui.presets.map((p): Row => {
        const op = PRESET_OPS[presetOp[p.name] ?? 0];
        const asking = confirmPreset === p.name;
        return {
          label: p.name,
          action: asking ? `Press again to ${op.toLowerCase()}` : op,
          move: (dir) => {
            confirmPreset = undefined;
            presetOp[p.name] = ((presetOp[p.name] ?? 0) + dir + PRESET_OPS.length) % PRESET_OPS.length;
          },
          run: () => {
            if (op === "Apply") {
              const changes = Object.entries($state.snapshot(p.ui))
                .filter(([k]) => k in settings.ui)
                .map(([k, v]): [string, unknown] => [`/ui/${k}`, v]);
              return void toAgent({ type: "set_settings", changes });
            }
            if (!asking) return void (confirmPreset = p.name);
            confirmPreset = undefined;
            if (op === "Overwrite") return savePreset(p.name);
            presetOp[p.name] = 0;
            void toAgent({ type: "set_setting", path: "/ui/presets", value: $state.snapshot(settings.ui.presets).filter((o) => o.name !== p.name) });
          },
          note: "Saved look. Left/right picks Apply, Overwrite or Delete.",
        };
      }),
      {
        label: "Save as preset",
        action: "Name…",
        run: () => onenter("Name for this preset (a saved name is replaced)", savePreset),
        note: "Saves the look: Screen, Cases and Motion & sound, with the start view, the layouts and each layout's own look.",
      },
    ];
  }

  function layoutSwitch(l: Layout): Row {
    const start = l === settings.ui.default_layout;
    return {
      label: LAYOUT_LABEL[l],
      value: layoutsOn(settings.ui).includes(l),
      choices: ON_OFF,
      set: (on) => {
        if (start) return;
        const hidden = $state.snapshot(settings.ui.hidden_layouts).filter((h) => h !== l);
        void toAgent({ type: "set_setting", path: "/ui/hidden_layouts", value: on ? hidden : [...hidden, l] });
      },
      note: start
        ? "The start layout is always on. Pick another start layout to switch this one off."
        : "Off: the layout button skips it",
    };
  }

  const pages = $derived<{ title: string; rows: Row[] }[]>([
    {
      title: "Games",
      rows: [
        {
          label: "Start view",
          path: "/ui/default_view",
          choices: VIEWS.map((v) => ({ value: v, label: VIEW_LABEL[v] })),
          note: "Sort order the launcher opens with",
        },
        {
          label: "Games not installed",
          path: "/ui/show_uninstalled",
          choices: [
            { value: true, label: "Show" },
            { value: false, label: "Hide" },
          ],
          note: "Steam and Epic games you own but have not installed. The library's filter icon switches this too.",
        },
        { label: "Trailers", path: "/ui/trailers", choices: ON_OFF, note: "A game's store trailer plays behind its details and on top of Rows" },
        { label: "Trailer sound", path: "/ui/trailer_sound", choices: ON_OFF, note: "The trailer behind the details plays its sound; on top of Rows it stays silent" },
        {
          label: "Screenshots in details",
          path: "/ui/detail_screenshots",
          choices: ON_OFF,
          note: "A row of the store's screenshots under a game's description. Y shows them full screen either way.",
        },
        {
          label: "Launcher while playing",
          path: "/shell/keep_while_playing",
          choices: [
            { value: false, label: "Closed" },
            { value: true, label: "Kept running" },
          ],
          note: "Closed gives the game the launcher's memory; kept running, it comes back faster after the game and with Guide",
        },
        {
          label: "After a game",
          path: "/shell/return_after_game",
          choices: [
            { value: true, label: "Back to sofa" },
            { value: false, label: "Stay on the desktop" },
          ],
        },
        {
          label: "Steam overlay",
          path: "/shell/overlays_off/steam",
          choices: OVERLAY,
          note: "Off, sofa turns Steam's in-game overlay off in Steam's own settings, the next time Steam is closed; back to Leave, it turns it on again",
        },
        {
          label: "Ubisoft Connect overlay",
          path: "/shell/overlays_off/ubisoft",
          choices: OVERLAY,
          note: "As Steam's: changed in Ubisoft Connect's settings while it is closed",
        },
        {
          label: "Xbox Game Bar",
          path: "/shell/overlays_off/game_bar",
          choices: OVERLAY,
          note: "Off, the Guide button no longer opens the Game Bar as well (Windows' \"Allow your controller to open Game Bar\")",
        },
        { label: "Game library", action: scanning ? "Scanning…" : "Rescan stores", run: () => void rescan() },
        {
          label: "Art source",
          path: "/ui/art_source",
          choices: [
            { value: "steamgriddb", label: "SteamGridDB" },
            { value: "steam_store", label: "Steam store" },
          ],
          note: "Where games without art get their cover, background and logo. SteamGridDB needs a free key (Setup); a game's case editor offers the Steam store's either way.",
        },
      ],
    },
    {
      title: "Layouts",
      rows: [
        {
          label: "Start layout",
          path: "/ui/default_layout",
          choices: LAYOUTS.map((l) => ({ value: l, label: LAYOUT_LABEL[l] })),
          note: "The layout the launcher opens with",
        },
        ...LAYOUTS.map(layoutSwitch),
        {
          label: "Desktop layout",
          path: "/ui/desktop_window",
          choices: [
            { value: false, label: "Full screen" },
            { value: true, label: "Window" },
          ],
          note: "In a window you move and size it yourself (sofa remembers where). With a game running, Guide still shows its menu full screen.",
        },
      ],
    },
    {
      title: "Screen",
      rows: [
        {
          label: "Text size",
          path: "/ui/text_size",
          choices: [
            { value: "normal", label: "Normal" },
            { value: "large", label: "Large" },
            { value: "larger", label: "Larger" },
          ],
          note: "All of sofa's text; the art on the cases stays as it is",
        },
        {
          label: "High contrast",
          path: "/ui/contrast",
          choices: ON_OFF,
          note: "Full-bright text, firmer lines and a thicker focus frame. On by itself when Windows asks for more contrast",
        },
        {
          label: "Button hints",
          path: "/ui/hints",
          choices: [
            { value: "top", label: "Top" },
            { value: "bottom", label: "Bottom" },
            { value: "hidden", label: "Hidden" },
          ],
        },
        {
          label: "Button icons",
          path: "/ui/glyphs",
          choices: [
            { value: null, label: "Match controller" },
            { value: "xbox", label: "Xbox" },
            { value: "playstation", label: "PlayStation" },
            { value: "nintendo", label: "Nintendo" },
            { value: "steam_deck", label: "Steam Deck" },
          ],
        },
        {
          label: "Shortcut badges",
          path: "/ui/shortcut_badges",
          choices: ON_OFF,
          note: "The selected icon shows the button or key that does the same from anywhere",
        },
        {
          label: "Clock",
          path: "/ui/clock",
          choices: [
            { value: "h24", label: "24-hour" },
            { value: "h12", label: "12-hour" },
            { value: "off", label: "Off" },
          ],
        },
        {
          label: "sofa logo",
          path: "/ui/wordmark",
          choices: [
            { value: "both", label: "Icon and name" },
            { value: "icon", label: "Icon" },
            { value: "text", label: "Name" },
          ],
          note: "The logo top left",
        },
        { label: "Game count", path: "/ui/game_count", choices: ON_OFF },
        {
          label: "Background blur",
          path: "/ui/background_blur",
          min: 0,
          max: 100,
          step: 10,
          show: (v) => (v ? `${v}%` : "Off"),
          note: "Softens the game's art behind the cases",
        },
        {
          label: "Dim when idle",
          path: "/ui/idle_dim",
          choices: [
            { value: 0, label: "Never" },
            ...[5, 10, 15, 30, 60].map((m) => ({ value: m, label: `After ${m} min` })),
          ],
          note: "The screen darkens when nothing is pressed for a while, easier on the TV. Any button brings it back.",
        },
      ],
    },
    {
      title: "Cases",
      rows: scope !== "all" ? [scopeRow, ...layoutRows(scope)] : [
        scopeRow,
        { label: "Logo size", path: "/ui/logo_size", min: 50, max: 150, step: 10, show: (v) => `${v}%` },
        { label: "Backlight", path: "/ui/backlight", choices: ON_OFF, note: "The selected case glows in its cover's colours" },
        { label: "Reflections", path: "/ui/reflections", choices: ON_OFF },
        { label: "Case header", path: "/ui/case_header", choices: ON_OFF, note: "A white band with the sofa logo across the top of each cover" },
        {
          label: "Case colour",
          path: "/ui/case_color",
          choices: CASE_COLORS,
          note: "Platform: Xbox games in green cases, PC games in black. Change one game's case in its case editor.",
        },
        { label: "Light sweep", path: "/ui/glint", choices: ON_OFF, note: "A glint of light across the selected case now and then" },
        ...presetRows(),
      ],
    },
    {
      title: "Motion & sound",
      rows: [
        {
          label: "Case motion",
          path: "/ui/case_motion",
          choices: ON_OFF,
          note: "Cases glide and tilt; off, they jump. Windows animation effects off turns all motion off.",
        },
        {
          label: "Disc animation",
          path: "/ui/disc_animation",
          choices: ON_OFF,
          note: "At launch the case opens and the disc spins out; off, the game starts at once",
        },
        { label: "Fades", path: "/ui/fades", choices: ON_OFF, note: "Backgrounds and panels fade and slide in, the focus flows from button to button; off, all at once" },
        {
          label: "Sounds",
          path: "/ui/sounds",
          choices: ON_OFF,
          note: "Soft tones when you move, choose, open menus and start a game",
        },
        { label: "Volume", path: "/ui/volume", min: 0, max: 100, step: 10, show: (v) => `${v}%` },
      ],
    },
    {
      title: "Controller",
      rows: [
        {
          label: "Console selector",
          path: "/shell/console_selector",
          choices: ON_OFF,
          note: "Move through the launcher case by case. Off: with a mouse pointer.",
        },
        {
          label: "Desktop mouse",
          path: "/input/enabled",
          choices: ON_OFF,
          note: "Outside the launcher and games, the controller works as mouse and keyboard",
        },
        {
          label: "Pointer stick",
          path: "/input/mouse_stick",
          choices: [
            { value: "right", label: "Right" },
            { value: "left", label: "Left" },
          ],
          note: "The other stick scrolls",
        },
        { label: "Pointer speed", path: "/input/mouse_speed", min: 100, max: 6000, step: 100, show: String },
        {
          label: "Pointer size",
          path: "/input/pointer_size",
          min: 50,
          max: 300,
          step: 25,
          show: (v) => (v === 100 ? "Automatic" : `${v}%`),
          note: "Automatic fits the screen: larger on a TV. Only while the controller moves the mouse",
        },
        {
          label: "Precision curve",
          path: "/input/mouse_curve",
          min: 1,
          max: 4,
          step: 0.25,
          show: (v) => v.toFixed(2),
          note: "1 is linear; higher gives finer control near the centre",
        },
        {
          label: "Stick deadzone",
          path: "/input/deadzone",
          min: 0,
          max: 0.9,
          step: 0.05,
          show: (v) => `${Math.round(v * 100)}%`,
        },
        { label: "Scroll speed", path: "/input/scroll_speed", min: 1, max: 60, step: 1, show: String },
        {
          label: "On-screen keyboard",
          path: "/input/osk_pointer",
          choices: [
            { value: false, label: "D-pad" },
            { value: true, label: "Pointer" },
          ],
          note: "How you type on sofa's keyboard (Y on the desktop): move between keys with the D-pad, or point at them and press A",
        },
      ],
    },
    {
      title: "Keyboard",
      rows: [
        ...KEY_ROWS.map(([a, label]): Row => ({
          label,
          action: waiting === a ? "Press a key…" : keyLabel(settings.ui.keys[a]),
          run: () => (waiting = a),
          note: "Select, then press the new key (Esc cancels). The arrows, Enter and Esc always work too; Ctrl+Alt+Home opens sofa from anywhere.",
        })),
        {
          label: "Reset keys",
          action: "WASD and Space",
          run: () => void toAgent({ type: "set_setting", path: "/ui/keys", value: DEFAULT_SETTINGS.ui.keys }),
          note: "Left hand on WASD, right hand on the mouse",
        },
      ],
    },
    {
      title: "System",
      rows: [
        { label: "Start sofa at sign-in", path: "/startup/run_at_logon", choices: ON_OFF },
        { label: "Open the launcher at sign-in", path: "/startup/open_shell_at_logon", choices: ON_OFF },
        ...(settings.tv
          ? [
              { label: "TV off when the PC sleeps", path: "/tv/off_on_sleep", choices: ON_OFF },
              { label: "TV on when the PC wakes", path: "/tv/on_on_wake", choices: ON_OFF },
            ]
          : []),
        {
          label: "Setup",
          action: "Run again",
          run: () => {
            void toAgent({ type: "set_setting", path: "/ui/setup_done", value: false });
            onclose();
          },
          note: "The first-run guide: controller, sign-in, TV, library and covers",
        },
        updateRow,
        {
          label: "Diagnostics",
          action: exportLabel,
          run: () => {
            if (exported === true) return;
            exported = true;
            void toAgent({ type: "export_diagnostics" });
          },
          note: "Logs, settings (no keys or tokens) and the game list, zipped to the Desktop to send with a problem report.",
        },
        {
          label: "Reset settings",
          action: confirmReset ? "Press again to reset" : "Look and controller",
          run: () => {
            if (!confirmReset) return void (confirmReset = true);
            confirmReset = false;
            void toAgent({ type: "reset_settings" });
          },
          note: "The Layouts, Screen, Cases, Motion & sound and Controller pages back to their defaults. Games, keys, presets, sign-in and TV settings stay.",
        },
        {
          label: "Developer mode",
          path: "/ui/developer_mode",
          choices: ON_OFF,
          note: "A demo library with every case state, to try sofa without games. Your library is untouched.",
        },
        {
          label: "Showcase mode",
          path: "/ui/showcase_mode",
          choices: ON_OFF,
          note: "Well-known games with their real covers, backgrounds and logos from the Steam store, for screenshots and videos. Your library is untouched.",
        },
      ],
    },
  ]);

  let page = $state(0);
  let row = $state(0);
  const rows = $derived(pages[page].rows);
  const sel = $derived(Math.min(row, rows.length - 1));

  function change(r: Row, dir: 1 | -1) {
    if ("run" in r) return r.run();
    if ("set" in r) {
      const i = r.choices.findIndex((c) => c.value === r.value);
      return r.set(r.choices[(i + dir + r.choices.length) % r.choices.length].value);
    }
    const value = getAt(settings, r.path);
    let next: unknown;
    if ("choices" in r) {
      const i = r.choices.findIndex((c) => c.value === value);
      next = r.choices[(i + dir + r.choices.length) % r.choices.length].value;
    } else {
      const v = Math.round((value as number) / r.step + dir) * r.step;
      next = +Math.min(r.max, Math.max(r.min, v)).toFixed(2);
    }
    void toAgent({ type: "set_setting", path: r.path, value: next });
  }

  /** Mouse on a row: ‹ and › step that way, anywhere else steps on. */
  function click(r: Row, e: MouseEvent) {
    const at = e.target as Element;
    if (at.closest(".slide")) return;
    const dir = at.closest(".arrow:first-child") ? -1 : 1;
    if ("move" in r && at.closest(".arrow")) r.move?.(dir);
    else change(r, dir);
  }

  /** Click or drag on a slider: the value under the pointer. */
  let sent: number | undefined;
  function slide(r: Row, e: PointerEvent & { currentTarget: HTMLElement }) {
    if (!("min" in r)) return;
    if (e.type === "pointerdown") {
      if (e.button !== 0) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      sent = getAt(settings, r.path) as number;
    } else if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const { left, width } = e.currentTarget.getBoundingClientRect();
    const at = r.min + Math.min(1, Math.max(0, (e.clientX - left) / width)) * (r.max - r.min);
    const next = +Math.min(r.max, Math.max(r.min, Math.round(at / r.step) * r.step)).toFixed(2);
    // Only a new step: the agent saves every one.
    if (next === sent) return;
    sent = next;
    void toAgent({ type: "set_setting", path: r.path, value: next });
  }

  function turn(dir: 1 | -1) {
    page = (page + dir + pages.length) % pages.length;
    row = 0;
  }

  export function nav(n: Nav) {
    // Waiting for a key: the pad's B (or anything else) cancels.
    if (waiting) {
      waiting = undefined;
      return;
    }
    const count = rows.length;
    if (n !== "accept") {
      confirmReset = false;
      if (n !== "left" && n !== "right") confirmPreset = undefined;
    }
    switch (n) {
      case "up":
        row = (sel + count - 1) % count;
        return;
      case "down":
        row = (sel + 1) % count;
        return;
      case "left":
      case "right":
        const r = rows[sel];
        if ("move" in r) r.move?.(n === "left" ? -1 : 1);
        else if (!("run" in r)) change(r, n === "left" ? -1 : 1);
        return;
      case "accept":
        change(rows[sel], 1);
        return;
      case "left_shoulder":
      case "right_shoulder":
        turn(n === "left_shoulder" ? -1 : 1);
        return;
      case "back":
      case "settings":
        onclose();
    }
  }
</script>

<!-- Every value ends at the same right edge; the arrows keep their room when hidden. -->
{#snippet shown(text: string | undefined, arrows: boolean)}
  <span class="value"
    ><span class={["arrow", { off: !arrows }]}>‹</span>{text}<span class={["arrow", { off: !arrows }]}>›</span></span
  >
{/snippet}

<!-- Full screen: categories on the left (LB/RB or click), the page's rows on the right with the
     focused row's note in its own strip under them, so nothing overlaps. -->
<nav class="menu-rail">
  <h2 class="menu-title">Settings</h2>
  {#each pages as p, i (p.title)}
    <button
      class={["menu-tab", { on: i === page, notice: p.rows.some((r) => r.notice) }]}
      tabindex="-1"
      onclick={() => {
        page = i;
        row = 0;
      }}>{p.title}</button
    >
  {/each}
  {#if !keys}<p class="menu-turn">{@render key("lb")}{@render key("rb")}</p>{/if}
</nav>
<section class="menu-page">
  {#key page}
  <div class="rows menu-in">
    {#each rows as r, i (i)}
      {@const value = "path" in r ? getAt(settings, r.path) : "set" in r ? r.value : undefined}
      <button
        class={["menu-row", "row", { focused: i === sel }]}
        tabindex="-1"
        onclick={(e) => (i === sel ? click(r, e) : (row = i))}
        onmousemove={(e) => pointerMoved(e) && i !== sel && (row = i)}
        {@attach (el) => {
          if (i === sel) el.scrollIntoView({ block: "nearest" });
        }}
      >
        <span class="label">{r.label}{#if r.notice}<span class="notice-dot"></span>{/if}</span>
        {#if "run" in r}
          {@render shown(r.action, !!r.move)}
        {:else if "choices" in r && r.choices === ON_OFF}
          <span class={["switch", { on: value === true }]} aria-label={value === true ? "On" : "Off"}><span></span></span>
        {:else if "choices" in r}
          {@render shown(r.choices.find((c) => c.value === value)?.label, true)}
        {:else}
          {@const v = value as number}
          <!-- Mouse only: the row takes the keys and the pad. -->
          <span class="slide" role="presentation" onpointerdown={(e) => slide(r, e)} onpointermove={(e) => slide(r, e)}>
            <span class="track"><span style:width="{((v - r.min) / (r.max - r.min)) * 100}%"></span></span>
          </span>
          {@render shown(r.show(v), true)}
        {/if}
      </button>
    {/each}
  </div>
  {/key}
  <p class="menu-note">{rows[sel].note ?? ""}</p>
  <!-- With a pad the launcher's own hint bar says how to close. -->
  {#if keys}
    <p class="hints menu-hints">
      {@render icon(tool("east", "Close", XIcon, onclose))}
    </p>
  {/if}
</section>

<style>
  /* Something new on this row (an update): the same dot as on its tab. */
  .notice-dot {
    display: inline-block;
    width: 0.8vh;
    height: 0.8vh;
    margin-left: 0.8vw;
    border-radius: 50%;
    background: currentColor;
    vertical-align: 0.3em;
  }

  /* Scrolls when a page is longer; the edges fade so a cut row reads as "more". */
  .rows {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    scrollbar-width: none;
    display: flex;
    flex-direction: column;
    gap: 0.4vh;
    /* Room as deep as the fades, so the first and last rows are clear of them. */
    padding: 2.5vh 0.6vh 4.5vh;
    mask-image: linear-gradient(transparent, #000 2vh, #000 calc(100% - 4vh), transparent);
  }

  /* Label | slider | value (the look is .menu-row). The value column is at least 14vw
     wide, so every slider sits at the same place and every value ends at the same edge. */
  .row {
    display: grid;
    grid-template-columns: 1fr auto minmax(14vw, max-content);
    /* scrollIntoView keeps the focused row out of the fades. */
    scroll-margin-block: 2.5vh 4.5vh;
  }
  /* The arrows hang outside the text (into the row's padding), so every value ends at
     the same edge as the switches and nothing shifts when they appear. */
  .value {
    grid-column: 3;
    justify-self: end;
    position: relative;
    display: flex;
    align-items: center;
    font-variant-numeric: tabular-nums;
  }

  .row.focused .value {
    font-weight: 600;
  }

  .arrow {
    position: absolute;
    padding: 0 0.5vw;
    visibility: hidden;
  }

  .arrow:first-child {
    right: 100%;
  }

  .arrow:last-child {
    left: 100%;
  }

  .row.focused .arrow:not(.off) {
    visibility: visible;
  }

  /* On/Off: a switch, filled when on. */
  .switch {
    grid-column: 3;
    justify-self: end;
    position: relative;
    width: 5.2vh;
    height: 2.8vh;
    border-radius: 1.4vh;
    box-shadow: inset 0 0 0 0.25vh currentColor;
    opacity: 0.7;
    transition:
      background-color 120ms ease-out,
      opacity 120ms ease-out;
  }

  .switch > span {
    position: absolute;
    top: 0.55vh;
    left: 0.55vh;
    width: 1.7vh;
    height: 1.7vh;
    border-radius: 50%;
    background: currentColor;
    transition: translate 120ms ease-out;
  }

  .switch.on {
    opacity: 1;
    background: currentColor;
  }

  .switch.on > span {
    translate: 2.4vh 0;
    background: var(--stage);
  }

  .row.focused .switch {
    opacity: 1;
  }

  /* Taller than the line it draws, so the mouse can hit it. */
  .slide {
    grid-column: 2;
    padding-block: 1.6vh;
    touch-action: none;
  }

  .track {
    display: block;
    width: 14vw;
    height: 0.8vh;
    border-radius: 0.4vh;
    background: var(--line-strong);
    overflow: hidden;
  }

  .track > span {
    display: block;
    height: 100%;
    background: currentColor;
  }

  @media (prefers-reduced-motion: reduce) {
    .row,
    .switch,
    .switch > span {
      transition: none;
    }
  }
</style>
