<script lang="ts">
  // First-run setup: one page per step (controller, sign-in, TV, library, art), each a
  // column of choices driven like the Settings rows: up/down picks, A presses, B goes back a
  // step. Shown until finished or skipped (`/ui/setup_done`); Settings > System runs it again.
  import { onMount } from "svelte";
  import type { LucideIcon } from "@lucide/svelte";
  import ArrowRightIcon from "@lucide/svelte/icons/arrow-right";
  import BluetoothIcon from "@lucide/svelte/icons/bluetooth";
  import CheckIcon from "@lucide/svelte/icons/check";
  import KeyRoundIcon from "@lucide/svelte/icons/key-round";
  import RefreshCwIcon from "@lucide/svelte/icons/refresh-cw";
  import SearchIcon from "@lucide/svelte/icons/search";
  import SkipForwardIcon from "@lucide/svelte/icons/skip-forward";
  import StoreIcon from "@lucide/svelte/icons/store";
  import TvIcon from "@lucide/svelte/icons/tv";
  import {
    onSetup,
    rescan,
    toAgent,
    type FoundTv,
    type PadStyle,
    type Settings,
  } from "./agent";
  import { pointerMoved, type Nav } from "./grid";
  import { tr, trCount } from "./i18n.svelte";
  import { SOURCE_LABEL, type GameTile } from "./library";
  import type { Key } from "./nl";

  type Props = {
    settings: Settings;
    games: GameTile[];
    scanning: boolean;
    padStyle: PadStyle;
    padConnected: boolean;
    /** Ask for text (App's letter board, or the keyboard); `done` gets what was typed. */
    onenter: (note: string, done: (text: string) => void) => void;
  };
  let { settings, games, scanning, padStyle, padConnected, onenter }: Props = $props();

  type Choice = { label: string; icon: LucideIcon; run: () => void };
  type Page = { title: string; text: string[]; status?: string; busy?: boolean; choices: Choice[] };

  const STEPS = ["controller", "signin", "tv", "library", "art", "done"] as const;
  const STEP_LABEL: Record<(typeof STEPS)[number], Key> = {
    controller: "Controller",
    signin: "Sign-in",
    tv: "TV",
    library: "Games",
    art: "Art",
    done: "Done",
  };
  const PAD_NAME: Record<PadStyle, string> = { xbox: "Xbox", playstation: "PlayStation", nintendo: "Nintendo", steam_deck: "Steam Deck" };

  let step = $state(0);
  let at = $state(0);
  let status = $state<{ art_key: boolean; logon_service: boolean }>();
  /** TVs found by the last search; undefined until one ran. */
  let tvs = $state<FoundTv[]>();
  let searching = $state(false);
  let pairing = $state<FoundTv>();
  let tvProblem = $state<string>();
  let keyBusy = $state(false);
  let keyProblem = $state<string>();

  onMount(() => {
    const stop = onSetup((m) => {
      switch (m.type) {
        case "setup_status":
          status = m;
          return;
        case "tvs":
          tvs = m.tvs;
          searching = false;
          at = 0;
          return;
        case "tv_paired":
          pairing = undefined;
          tvProblem = m.problem;
          at = 0;
          return;
        case "art_key_saved":
          keyBusy = false;
          keyProblem = m.problem;
          at = 0;
          // A key just saved means SteamGridDB is wanted.
          if (!m.problem && settings.ui.art_source !== "steamgriddb")
            void toAgent({ type: "set_setting", path: "/ui/art_source", value: "steamgriddb" });
      }
    });
    void toAgent({ type: "setup_status" });
    return stop;
  });

  function go(to: number) {
    step = Math.max(0, Math.min(STEPS.length - 1, to));
    at = 0;
  }
  const next = () => go(step + 1);
  const finish = () => void toAgent({ type: "set_setting", path: "/ui/setup_done", value: true });

  function search() {
    searching = true;
    tvProblem = undefined;
    void toAgent({ type: "find_tvs" });
  }

  function pair(tv: FoundTv) {
    pairing = tv;
    tvProblem = undefined;
    void toAgent({ type: "pair_tv", ip: tv.ip, mac: tv.mac });
  }

  /** No key: the Steam store's art (Settings > Games > Art source switches back). */
  function steamArt() {
    void toAgent({ type: "set_setting", path: "/ui/art_source", value: "steam_store" });
    next();
  }

  function enterKey() {
    keyProblem = undefined;
    onenter(tr("SteamGridDB API key"), (text) => {
      const key = text.trim().toLowerCase();
      if (!key) return;
      keyBusy = true;
      keyProblem = undefined;
      void toAgent({ type: "set_art_key", key });
    });
  }

  const shown = $derived(games.filter((g) => !g.hidden));
  const perStore = $derived(
    Object.entries(
      shown.reduce<Record<string, number>>((n, g) => {
        const store = SOURCE_LABEL[g.source];
        n[store] = (n[store] ?? 0) + 1;
        return n;
      }, {}),
    )
      .sort((a, b) => b[1] - a[1])
      .map(([store, n]) => `${store} ${n}`)
      .join(" · "),
  );

  const page: Page = $derived.by(() => {
    const go_on = { label: tr("Continue"), icon: ArrowRightIcon, run: next };
    switch (STEPS[step]) {
      case "controller":
        return {
          title: tr("Welcome to sofa"),
          text: [tr("A few steps to get your couch set up. Everything works with a controller; keyboard and mouse work too.")],
          status: padConnected
            ? tr("Controller connected ({pad} buttons)", { pad: PAD_NAME[padStyle] })
            : tr("No controller found. Plug one in with a USB cable, or pair it over Bluetooth: hold its pairing button, then add it in Windows."),
          choices: [
            go_on,
            { label: tr("Open Bluetooth settings"), icon: BluetoothIcon, run: () => void toAgent({ type: "open_windows_settings", page: "bluetooth" }) },
            { label: tr("Skip setup"), icon: SkipForwardIcon, run: finish },
          ],
        };
      case "signin":
        return {
          title: tr("Sign in with the controller"),
          text: [tr("At the lock screen sofa shows a number pad, so you type your Windows PIN with the controller.")],
          status:
            status &&
            (status.logon_service
              ? tr("The lock-screen number pad is installed.")
              : tr("The lock-screen number pad is not installed yet; the sofa installer adds it.")),
          choices: [
            go_on,
            { label: tr("Set up a Windows PIN"), icon: KeyRoundIcon, run: () => void toAgent({ type: "open_windows_settings", page: "sign_in" }) },
          ],
        };
      case "tv": {
        const found = (tvs ?? []).map((tv) => ({ label: `${tv.name} · ${tv.ip}`, icon: TvIcon, run: () => pair(tv) }));
        const look = { label: tvs ? tr("Search again") : tr("Search for TVs"), icon: SearchIcon, run: search };
        return {
          title: tr("Your TV"),
          text: [tr("sofa can switch a Samsung TV on when the PC wakes and off when it sleeps. Turn the TV on; it has to be on the same network as the PC.")],
          status: pairing
            ? tr("Choose Allow on {tv}…", { tv: pairing.name })
            : searching
              ? tr("Looking for TVs…")
              : (tvProblem ??
                (settings.tv
                  ? tr("Paired with the TV at {ip}", { ip: settings.tv.ip })
                  : tvs?.length === 0
                    ? tr("No TV found. Is it on, and on the same network?")
                    : undefined)),
          busy: !!pairing || searching,
          choices:
            pairing || searching
              ? []
              : settings.tv
                ? [go_on, ...found, look]
                : [...found, look, { label: tr("Skip"), icon: SkipForwardIcon, run: next }],
        };
      }
      case "library":
        return {
          title: tr("Your games"),
          text: [shown.length ? `${trCount(shown.length, "{n} game", "{n} games")}: ${perStore}` : tr("sofa looks in Steam, Epic, GOG, EA, Ubisoft, Battle.net, Rockstar and Xbox.")],
          status: scanning
            ? tr("Scanning your stores…")
            : shown.length === 0
              ? tr("No games found yet. Install some, then scan again.")
              : undefined,
          busy: scanning,
          choices: [go_on, { label: tr("Scan again"), icon: RefreshCwIcon, run: () => void rescan() }],
        };
      case "art":
        return {
          title: tr("Covers and logos"),
          text: [
            tr("sofa gets covers, logos and backgrounds from SteamGridDB, a free community site with art for nearly every game, or from the Steam store (games on Steam only)."),
            tr("For a key: make a free account at steamgriddb.com, open Preferences, then API, and generate one."),
          ],
          status: keyBusy
            ? tr("Checking the key…")
            : (keyProblem ??
              (settings.ui.art_source === "steam_store"
                ? tr("Using the Steam store's art; games not on Steam get a generated cover.")
                : status?.art_key
                  ? tr("SteamGridDB is set up; missing art is on its way.")
                  : undefined)),
          busy: keyBusy,
          choices: keyBusy
            ? []
            : status?.art_key || settings.ui.art_source === "steam_store"
              ? [go_on, { label: status?.art_key ? tr("Change key") : tr("Enter key"), icon: KeyRoundIcon, run: enterKey }]
              : [
                  { label: tr("Enter key"), icon: KeyRoundIcon, run: enterKey },
                  { label: tr("Use Steam store art instead"), icon: StoreIcon, run: steamArt },
                  { label: tr("Skip"), icon: SkipForwardIcon, run: next },
                ],
        };
      case "done":
        return {
          title: tr("All set"),
          text: [tr("Change any of this later in Settings.")],
          choices: [{ label: tr("Start"), icon: CheckIcon, run: finish }],
        };
    }
  });

  const sel = $derived(Math.max(0, Math.min(at, page.choices.length - 1)));

  export function nav(n: Nav) {
    const count = page.choices.length;
    switch (n) {
      case "up":
      case "left":
        at = Math.max(0, sel - 1);
        return;
      case "down":
      case "right":
        at = Math.min(count - 1, sel + 1);
        return;
      case "accept":
        page.choices[sel]?.run();
        return;
      case "back":
        if (!pairing && !keyBusy) go(step - 1);
    }
  }
</script>

<div class="menu">
  <div class="menu-rail">
    <h2 class="menu-title">{tr("Setup")}</h2>
    {#each STEPS as s, i (s)}
      <span class={["menu-tab", { on: i === step, past: i < step }]} aria-current={i === step ? "step" : undefined}>{tr(STEP_LABEL[s])}</span>
    {/each}
  </div>
  {#key step}
  <section class="menu-page menu-in">
    <h3 class="title">{page.title}</h3>
    {#each page.text as t (t)}<p class="text">{t}</p>{/each}
    {#if page.status}
      <p class="status">{#if page.busy}<span class="spinner"></span>{/if}{page.status}</p>
    {/if}
    <div class="choices">
      {#each page.choices as c, i (c.label)}
        <button
          class={["menu-row", "choice", { focused: i === sel }]}
          tabindex="-1"
          onmousedown={(e) => e.preventDefault()}
          onmousemove={(e) => pointerMoved(e) && (at = i)}
          onclick={() => {
            at = i;
            c.run();
          }}
        >
          <span>{c.label}</span>
          <c.icon aria-hidden="true" />
        </button>
      {/each}
    </div>
  </section>
  {/key}
</div>

<style>
  /* Steps are taken in order: the ones done stay readable, the ones ahead dim. */
  .menu-tab.past {
    opacity: 0.85;
  }

  .title {
    margin: 0 0 2vh;
    font-size: var(--text-xl);
    font-weight: 600;
    color: var(--focus);
  }

  .text {
    max-width: 60ch;
    margin: 0 0 1vh;
    font-size: calc(2.4vh * var(--text-scale));
    line-height: 1.5;
    color: var(--ink-muted);
  }

  .status {
    display: flex;
    align-items: center;
    gap: 0.8em;
    max-width: 60ch;
    margin: 1vh 0 0;
    font-size: calc(2.4vh * var(--text-scale));
    line-height: 1.5;
    color: var(--ink);
  }
  .spinner {
    width: 1em;
    height: 1em;
    flex: none;
    box-sizing: border-box;
    border: 0.18em solid rgb(255 255 255 / 0.2);
    border-top-color: var(--focus);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(1turn);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .spinner {
      animation: none;
    }
  }

  .choices {
    display: flex;
    flex-direction: column;
    gap: 0.4vh;
    max-width: 44vw;
    margin-top: 4vh;
  }

  .choice :global(svg) {
    width: 3vh;
    height: 3vh;
    flex: none;
    opacity: 0.8;
  }
</style>
