import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const TABS_DIR = dirname(fileURLToPath(import.meta.url));
const DECK_TURN_PATH = resolve(TABS_DIR, "../../state/browse/deckTurn.ts");
const DECK_HIT_TARGET_PATH = resolve(TABS_DIR, "DeckHitTarget.tsx");
const DECK_BOTTOM_BAR_PATH = resolve(TABS_DIR, "DeckBottomBar.tsx");
const DECK_HEADER_PATH = resolve(TABS_DIR, "DeckHeader.tsx");
const BAR_GLASS_PATH = resolve(TABS_DIR, "../browsing/BarGlass.tsx");

type RenderedNode = { type: unknown; props: Record<string, unknown> };

const transpileCjs = (filePath: string) =>
  ts.transpileModule(readFileSync(filePath, "utf8"), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.React, target: ts.ScriptTarget.ES2022 },
  }).outputText;

const findNodes = (node: unknown, match: (el: RenderedNode) => boolean, out: RenderedNode[] = []): RenderedNode[] => {
  if (!node || typeof node !== "object") return out;
  if (Array.isArray(node)) {
    for (const item of node) findNodes(item, match, out);
    return out;
  }
  const el = node as RenderedNode;
  if (match(el)) out.push(el);
  const children = el.props?.children;
  if (typeof children === "function") {
    findNodes((children as (arg: Record<string, unknown>) => unknown)({ onPress: () => undefined, onLongPress: () => undefined, roles: { label: "#111111", secondaryLabel: "#666666", tertiaryLabel: "#999999", formAccent: "#007AFF" }, dark: false }), match, out);
  } else {
    findNodes(children, match, out);
  }
  return out;
};

type HookRuntime = {
  react: Record<string, unknown>;
  render: (fn: () => unknown) => unknown;
  flushEffects: () => void;
  cleanup: () => void;
  expand: (node: unknown) => unknown;
};

function createHookRuntime(): HookRuntime {
  const states: unknown[] = [];
  const refs: { current: unknown }[] = [];
  const effects: (() => (() => void) | void)[] = [];
  const cleanups: (() => void)[] = [];
  let stateCursor = 0;
  let refCursor = 0;

  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): RenderedNode => ({
    type,
    props: { ...(props ?? {}), ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }) },
  });

  const Fragment = Symbol("Fragment");

  const react: Record<string, unknown> = {
    Fragment,
    createElement,
    useCallback: <T,>(fn: T) => fn,
    useMemo: <T,>(fn: () => T) => fn(),
    useEffect: (fn: () => (() => void) | void) => {
      effects.push(fn);
    },
    useLayoutEffect: (fn: () => (() => void) | void) => {
      effects.push(fn);
    },
    useRef: <T,>(initial: T) => {
      const idx = refCursor++;
      if (!refs[idx]) refs[idx] = { current: initial };
      return refs[idx] as { current: T };
    },
    useState: <T,>(initial: T) => {
      const idx = stateCursor++;
      if (!(idx in states)) states[idx] = typeof initial === "function" ? (initial as () => T)() : initial;
      const setState = (next: T | ((prev: T) => T)) => {
        states[idx] = typeof next === "function" ? (next as (prev: T) => T)(states[idx] as T) : next;
      };
      return [states[idx] as T, setState] as const;
    },
  };

  const expand = (node: unknown): unknown => {
    if (!node || typeof node !== "object") return node;
    if (Array.isArray(node)) return node.map(expand);
    const el = node as RenderedNode;
    if (el.type === Fragment) return expand(el.props.children);
    if (typeof el.type === "function") return expand((el.type as (p: Record<string, unknown>) => unknown)(el.props));
    const children = el.props?.children;
    if (typeof children === "function") {
      return { ...el, props: { ...el.props, children: expand((children as (arg: Record<string, unknown>) => unknown)({ onPress: () => undefined, onLongPress: () => undefined, roles: { label: "#111111", secondaryLabel: "#666666", tertiaryLabel: "#999999", formAccent: "#007AFF" }, dark: false })) } };
    }
    return { ...el, props: { ...el.props, children: expand(children) } };
  };

  const flushEffects = () => {
    while (effects.length > 0) {
      const fn = effects.shift()!;
      const drop = fn();
      if (typeof drop === "function") cleanups.push(drop);
    }
  };

  return {
    react,
    expand,
    render: (fn: () => unknown) => {
      stateCursor = 0;
      refCursor = 0;
      effects.length = 0;
      const tree = expand(fn());
      flushEffects();
      return tree;
    },
    flushEffects,
    cleanup: () => {
      while (cleanups.length > 0) cleanups.pop()!();
    },
  };
}

function loadDeckTurn() {
  const code = transpileCjs(DECK_TURN_PATH);
  const baseRequire = createRequire(DECK_TURN_PATH);
  const mod = { exports: {} as Record<string, unknown> };
  const mocks: Record<string, unknown> = {
    "react-native-reanimated": {
      makeMutable: <T,>(value: T) => ({ value }),
      runOnUI: <T extends (...args: never[]) => unknown>(fn: T) => fn,
    },
    zustand: {
      create: () => (init: () => Record<string, unknown>) => {
        let state = init();
        const hook = () => state;
        hook.getState = () => state;
        hook.setState = (next: Record<string, unknown>) => {
          state = { ...state, ...next };
        };
        return hook;
      },
    },
  };
  new Function("require", "module", "exports", code)((s: string) => (s in mocks ? mocks[s] : baseRequire(s)), mod, mod.exports);
  return mod.exports as {
    deckTurn: {
      prepared: { value: { controls: Record<string, { left: number; top: number; right: number; bottom: number }> } | null };
      pressed: { value: string };
      live: { value: number };
      reconciled: { value: number };
    };
    prepareDeck: (base: { tabId: string; order: readonly string[]; revision: string } | null) => void;
    takeDeckTurn: () => number;
    pressDeckControl: (control: string, x: number, y: number) => boolean;
    liftDeckControl: (control: string, x: number, y: number) => { control: string } | null;
    forgetPreparedDeck: () => void;
  };
}

function createGestureMock() {
  const GestureDetector = Symbol("GestureDetector");
  const Tap = () => {
    const chain: Record<string, unknown> = {};
    for (const method of ["withTestId", "enabled", "maxDistance", "maxDuration", "onTouchesDown", "onBegin", "onEnd", "onFinalize"]) {
      chain[method] = () => chain;
    }
    return chain;
  };
  return { GestureDetector, Gesture: { Tap } };
}

function loadDeckHitTarget(runtime: HookRuntime, deckTurn: ReturnType<typeof loadDeckTurn>, View: symbol) {
  const code = transpileCjs(DECK_HIT_TARGET_PATH);
  const baseRequire = createRequire(DECK_HIT_TARGET_PATH);
  const mod = { exports: {} as Record<string, unknown> };
  const gesture = createGestureMock();
  const mocks: Record<string, unknown> = {
    react: runtime.react,
    "react-native": { View },
    "react-native-reanimated": { runOnJS: (fn: unknown) => fn },
    "react-native-gesture-handler": gesture,
    "../../state/browse/store": { deckHitAccepted: () => undefined },
    "../../state/search/standbyReveal": { revealStandbyFromDeck: () => undefined },
    "../../state/browse/deckTurn": deckTurn,
  };
  new Function("require", "module", "exports", "React", code)((s: string) => (s in mocks ? mocks[s] : baseRequire(s)), mod, mod.exports, runtime.react);
  return mod.exports as {
    DeckHitTarget: (props: Record<string, unknown>) => RenderedNode;
    useGroupHitOrigin: (groupNative: boolean, insetLeft: number, rowTop: number) => { originX: number; originY: number; onGroupLayout?: (e: { nativeEvent: { layout: { x: number; y: number } } }) => void };
  };
}

function loadBarGlass(runtime: HookRuntime, options: { nativeGroup: boolean }, GlassGroup: symbol) {
  const code = transpileCjs(BAR_GLASS_PATH);
  const baseRequire = createRequire(BAR_GLASS_PATH);
  const mod = { exports: {} as Record<string, unknown> };
  const mocks: Record<string, unknown> = {
    react: runtime.react,
    "react-native": {},
    "../../state/settings/store": { usePreferences: (selector: (p: { interfaceStyle: string; glassClarity: number; barMatchesPage: boolean; barTint: string }) => unknown) => selector({ interfaceStyle: "glass", glassClarity: 0.5, barMatchesPage: false, barTint: "none" }) },
    "../../platform/systemGlass": { GlassGroup, glassGroupIsNative: () => options.nativeGroup, SystemGlass: Symbol("SystemGlass"), systemGlassIsNative: () => options.nativeGroup },
    "./barGlassRules": {
      barGlassDarkOverride: () => false,
      barGlassTint: () => undefined,
      barUsesSystemGlass: (native: boolean) => native,
      inkOnGlass: () => false,
    },
    "./barTint": {
      useBarTint: () => ({ glass: null }),
    },
    "../ui": {
      ChromeSurface: Symbol("ChromeSurface"),
      floatingBarLayout: { control: 48, gap: 12 },
      SurfaceInkProvider: Symbol("SurfaceInkProvider"),
      useDesign: () => "redesigned",
      useProfileLook: () => ({ isNeutral: true, tint: "#000" }),
      useTheme: () => ({ dark: false }),
    },
  };
  new Function("require", "module", "exports", "React", code)((s: string) => (s in mocks ? mocks[s] : baseRequire(s)), mod, mod.exports, runtime.react);
  return mod.exports;
}

test("DeckHitTarget applies origin offsets for pressDeckControl and never squishes on press", () => {
  const source = readFileSync(DECK_HIT_TARGET_PATH, "utf8");
  assert.equal(source.includes("DECK_PRESSED_SCALE"), false, "DeckHitTarget removes 0.94 press squish constant");
  assert.equal(source.includes("scale:"), false, "DeckHitTarget applies no press scale transform");

  const runtime = createHookRuntime();
  const deckTurn = loadDeckTurn();
  const View = Symbol("View");
  const { DeckHitTarget } = loadDeckHitTarget(runtime, deckTurn, View);

  deckTurn.prepareDeck({ tabId: "tab-1", order: ["tab-1"], revision: "0:" });
  deckTurn.takeDeckTurn();
  deckTurn.deckTurn.pressed.value = "plus";

  const tree = runtime.render(() =>
    (runtime.react.createElement as (t: unknown, p: Record<string, unknown>, c: unknown) => RenderedNode)(
      DeckHitTarget,
      { control: "plus", live: true, originX: 38, originY: 760, style: { width: 48, height: 48 } },
      "plus",
    ),
  );
  const hitView = findNodes(tree, (el) => el.props?.testID === "deckHit-plus")[0]!;
  assert.equal(hitView.type, View);
  assert.deepEqual(hitView.props.style, { width: 48, height: 48 }, "pressed DeckHitTarget carries no scale transform");

  (hitView.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 278, y: 0, width: 48, height: 48 } },
  });
  assert.deepEqual(deckTurn.deckTurn.prepared.value?.controls.plus, { left: 316, top: 760, right: 364, bottom: 808 });

  assert.equal(deckTurn.pressDeckControl("plus", 300, 784), false, "tap in old un-offset bounds is rejected");
  assert.equal(deckTurn.pressDeckControl("plus", 340, 784), true, "center tap in visible bounds is accepted");
  assert.equal(deckTurn.liftDeckControl("plus", 340, 784)?.control, "plus");
});

test("DeckBottomBar registers screen hit bounds accurately in native BarGlassGroup and fallback modes", () => {
  const runBottomBar = (nativeGroup: boolean) => {
    const runtime = createHookRuntime();
    const deckTurn = loadDeckTurn();
    const View = Symbol("View");
    const GlassGroup = Symbol("GlassGroup");
    const hitTargetMod = loadDeckHitTarget(runtime, deckTurn, View);
    const barGlassMod = loadBarGlass(runtime, { nativeGroup }, GlassGroup);

    const code = transpileCjs(DECK_BOTTOM_BAR_PATH);
    const baseRequire = createRequire(DECK_BOTTOM_BAR_PATH);
    const mod = { exports: {} as Record<string, unknown> };
    const AnimatedView = Symbol("Animated.View");
    const Stub = (name: string) => Symbol(name);
    const mocks: Record<string, unknown> = {
      react: runtime.react,
      "../ui/IncognitoEyes": { IncognitoEyes: Stub("IncognitoEyes") },
      "../../lib/sharedWords": { actionWords: { newTab: "New Tab", newIncognitoTab: "New Incognito Tab", clearText: "Clear" }, destinationWords: { spaces: "Spaces" }, incognitoWords: { closeIncognitoTabs: "Close Incognito" } },
      "react-native": { Platform: { OS: "ios" }, Pressable: Stub("Pressable"), StyleSheet: { create: <T,>(s: T) => s }, TextInput: Stub("TextInput"), View },
      "react-native-reanimated": {
        __esModule: true,
        default: { View: AnimatedView, createAnimatedComponent: () => Stub("TurnTextInput") },
        dispatchCommand: () => undefined,
        runOnJS: (fn: unknown) => fn,
        useAnimatedKeyboard: () => ({ height: { value: 0 } }),
        useAnimatedReaction: () => undefined,
        useAnimatedRef: () => () => undefined,
        useAnimatedStyle: () => ({}),
        useEvent: () => () => undefined,
        useSharedValue: <T,>(value: T) => ({ value }),
        withSpring: (v: unknown) => v,
        withTiming: (v: unknown) => v,
      },
      "react-native-safe-area-context": { useSafeAreaInsets: () => ({ top: 59, right: 0, bottom: 34, left: 0 }) },
      "../../lib/deckGeometry": { floatingBarCenter: () => 58 },
      "../../state/app/haptics": { haptics: { barPress: () => undefined } },
      "../../state/browse/store": { deckHitAccepted: () => undefined, newTabFromDeckPlus: () => undefined, openSpacesFromDeck: () => undefined, switchDeckIncognito: () => undefined },
      "../../state/search/stageBar": { DECK_PLUS_MORPH_IDS: { anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" }, reportBarPill: () => () => undefined },
      "../../state/sync/hooks": { useSyncEnabled: () => false },
      "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
      "../../state/telemetry/telemetry": { countUsage: () => undefined },
      "../../state/toasts/store": { noteDeckBarTop: () => undefined, watchDeckBar: () => undefined },
      "../ui": {
        capsule: (n: number) => n / 2,
        chromeLayout: { barSideInset: 38 },
        controlSize: { bar: 48 },
        deckChromeLayout: { incognitoEyes: 18, barGap: 12, menuGap: 8, searchTrail: 12, searchLead: 12, searchSpacing: 8, searchGlyph: 14 },
        deckChromeMotion: { keyboard: 150 },
        FieldAccessory: Stub("FieldAccessory"),
        font: { callout: {} },
        iconRoles: { clearText: "xmark" },
        iPhoneOr: <T,>(a: T) => a,
        PlateInk: Stub("PlateInk"),
        ToggleIconButton: Stub("ToggleIconButton"),
        tabsCurve: { easeOut: () => 0 },
        tabsLayout: { menuWidth: 220 },
        tabsMotion: { barCollapseReduced: 100, barCollapse: {} },
        useBackdropDark: () => false,
        useReduceMotion: () => false,
        SystemGlyph: Stub("SystemGlyph"),
      },
      "../ui/MenuTrigger": { MenuTrigger: Stub("MenuTrigger") },
      "../ui/PressInPlace": { PressedGlyph: Stub("PressedGlyph") },
      "../ui/FabricCatchUp": { FabricCatchUp: Stub("FabricCatchUp") },
      "../browsing/ChromeGlass": { ChromeGlass: Stub("ChromeGlass") },
      "../browsing/BarGlass": barGlassMod,
      "../browsing/barTint": { TintedBar: ({ children }: { children: unknown }) => children },
      "./deckLook": { deckLook: { fieldCorner: 24, clearTrail: 8 } },
      "../search/useKeyboardHeight": { useKeyboardTopFromBottom: () => 0 },
      "./ChromeButtons": { FadingGlyphs: Stub("FadingGlyphs"), GlassCircleButton: Stub("GlassCircleButton"), PlusMenuButton: Stub("PlusMenuButton") },
      "../../lib/bottomBarSpan": {
        besideStrip: () => ({}),
        DECK_STRIP_SLOTS: { plus: 0, incognito: 0, more: 0 },
        deckBarSpan: () => ({ left: 38, right: 38 }),
        deckSpacesMenu: () => ({}),
        deckSpacesSlot: () => null,
        incognitoInHeader: () => false,
      },
      "./DeckHitTarget": hitTargetMod,
      "./DeckHeader": { DeckMoreButton: Stub("DeckMoreButton"), DeckSpacesSwitcher: Stub("DeckSpacesSwitcher"), useDeckSpaces: () => ({ spaces: [], current: null }) },
      "../../state/browse/deckTurn": deckTurn,
    };
    new Function("require", "module", "exports", "React", code)((s: string) => (s in mocks ? mocks[s] : baseRequire(s)), mod, mod.exports, runtime.react);
    const DeckBottomBar = mod.exports.DeckBottomBar as (props: Record<string, unknown>) => RenderedNode;

    deckTurn.prepareDeck({ tabId: "tab-1", order: ["tab-1"], revision: "0:" });
    deckTurn.takeDeckTurn();

    const renderBar = (shown = true) =>
      runtime.render(() =>
        (runtime.react.createElement as (t: unknown, p: Record<string, unknown>) => RenderedNode)(DeckBottomBar, {
          shown,
          barCenterY: 784,
          deckHeight: 874,
          width: 402,
          layout: { strip: null },
          incognito: false,
          onQuery: () => undefined,
          hits: true,
        }),
      );

    return { renderBar, deckTurn, GlassGroup };
  };

  const nativeCase = runBottomBar(true);
  const nativeTree = nativeCase.renderBar();
  const groupNode = findNodes(nativeTree, (el) => el.type === nativeCase.GlassGroup)[0]!;
  assert.ok(groupNode, "native mode wraps bottom bar controls in GlassGroup");
  const nativePlus = findNodes(nativeTree, (el) => el.props?.testID === "deckHit-plus")[0]!;
  (nativePlus.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 278, y: 0, width: 48, height: 48 } },
  });
  assert.deepEqual(nativeCase.deckTurn.deckTurn.prepared.value?.controls.plus, { left: 316, top: 760, right: 364, bottom: 808 });
  assert.equal(nativeCase.deckTurn.pressDeckControl("plus", 300, 784), false, "shifted tap in group-relative coordinates fails");
  assert.equal(nativeCase.deckTurn.pressDeckControl("plus", 340, 784), true, "center tap at visible 316-364 succeeds");

  (groupNode.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 38, y: 6, width: 326, height: 48 } },
  });
  nativeCase.renderBar();
  assert.deepEqual(nativeCase.deckTurn.deckTurn.prepared.value?.controls.plus, { left: 316, top: 766, right: 364, bottom: 814 }, "vertical group offset is applied to registered hit bounds");

  const fallbackCase = runBottomBar(false);
  const fallbackTree = fallbackCase.renderBar();
  assert.equal(findNodes(fallbackTree, (el) => el.type === fallbackCase.GlassGroup).length, 0, "fallback mode omits GlassGroup");
  const fallbackPlus = findNodes(fallbackTree, (el) => el.props?.testID === "deckHit-plus")[0]!;
  (fallbackPlus.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 316, y: 0, width: 48, height: 48 } },
  });
  assert.deepEqual(fallbackCase.deckTurn.deckTurn.prepared.value?.controls.plus, { left: 316, top: 760, right: 364, bottom: 808 }, "fallback mode does not double-count the 38pt horizontal inset");
  assert.equal(fallbackCase.deckTurn.pressDeckControl("plus", 340, 784), true, "fallback center tap succeeds");
  assert.equal(fallbackCase.deckTurn.pressDeckControl("plus", 380, 784), false, "double-shifted tap fails in fallback mode");

  const shownPlus = findNodes(nativeTree, (el) => el.props?.testID === "deckBarPlus")[0]!;
  assert.deepEqual(shownPlus.props.morphIds, { anchor: "searchStageDeckPlus", face: "searchStageDeckPlusFace" });
  const hiddenTree = nativeCase.renderBar(false);
  const hiddenPlus = findNodes(hiddenTree, (el) => el.props?.testID === "deckBarPlus")[0]!;
  assert.equal(hiddenPlus.props.morphIds, undefined);
});

test("DeckHeader registers screen hit bounds accurately in native BarGlassGroup and fallback modes", () => {
  const runHeader = (nativeGroup: boolean) => {
    const runtime = createHookRuntime();
    const deckTurn = loadDeckTurn();
    const View = Symbol("View");
    const GlassGroup = Symbol("GlassGroup");
    const hitTargetMod = loadDeckHitTarget(runtime, deckTurn, View);
    const barGlassMod = loadBarGlass(runtime, { nativeGroup }, GlassGroup);

    const code = transpileCjs(DECK_HEADER_PATH);
    const baseRequire = createRequire(DECK_HEADER_PATH);
    const mod = { exports: {} as Record<string, unknown> };
    const Stub = (name: string) => Symbol(name);
    const IncognitoSwitchMenu = (props: Record<string, unknown>) =>
      (runtime.react.createElement as (t: unknown, p: Record<string, unknown>, c: unknown) => RenderedNode)(
        hitTargetMod.DeckHitTarget,
        { control: "privacy", live: props.hits, originX: props.originX, originY: props.originY },
        "privacy",
      );
    const mocks: Record<string, unknown> = {
      react: runtime.react,
      "react-native": { StyleSheet: { create: <T,>(s: T) => s }, View },
      "react-native-reanimated": { __esModule: true, default: { View: Stub("Animated.View") } },
      "../../lib/sharedWords": { actionWords: { more: "More" }, destinationWords: { archive: "Archive", spaces: "Spaces", history: "History", bookmarks: "Bookmarks", downloads: "Downloads", settings: "Settings" } },
      "../../state/app/haptics": { haptics: { barPress: () => undefined, selection: () => undefined } },
      "../../state/browse/store": { openArchive: () => undefined, openSpaces: () => undefined },
      "../../state/library/store": { openLibraryFromDeck: () => undefined },
      "../../state/browse/tabMenus": { menuOpenedHaptic: () => undefined },
      "../../state/settings/hooks": { openSettings: () => undefined },
      "../../state/sync/actions": { selectProfile: () => undefined },
      "../../state/sync/hooks": {
        useSelectedProfile: () => ({ syncId: "p1", name: "Work", icon: null }),
        useSyncStatus: () => ({ isEnabled: true }),
        useSyncView: () => ({ profiles: [{ syncId: "p1", name: "Work", icon: null }, { syncId: "p2", name: "Personal", icon: null }] }),
      },
      "../../state/tabs/hooks": { useIncognito: () => false },
      "../../state/telemetry/telemetry": { countUsage: () => undefined },
      "../ui": {
        browseLayout: { hitTarget: 44 },
        capsule: (n: number) => n / 2,
        deckChromeLayout: { headerCenter: 28, headerCircle: 40, menuGap: 8, headerGap: 10 },
        font: { body: {} },
        iconRoles: { more: "ellipsis" },
        PlateText: Stub("PlateText"),
        PressInPlace: Stub("PressInPlace"),
        SurfaceInkProvider: Stub("SurfaceInkProvider"),
        tabsLayout: { menuWidth: 220 },
        useBackdropDark: () => false,
      },
      "./deckLook": { deckLook: { switcherHeight: 36, switcherLead: 12, switcherTrail: 10 } },
      "../ui/MenuTrigger": { MenuTrigger: Stub("MenuTrigger"), spaceSystemImage: () => undefined },
      "../ui/PressInPlace": { PressedGlyph: Stub("PressedGlyph") },
      "../search/StartSpaces": { SpaceTitle: Stub("SpaceTitle"), spaceMenuSymbol: () => null },
      "./ChromeButtons": { FadingGlyphs: Stub("FadingGlyphs"), GlassCircleButton: Stub("GlassCircleButton") },
      "./DeckHitTarget": hitTargetMod,
      "./DeckBottomBar": { IncognitoSwitchMenu, SPACES_HINT: "Spaces" },
      "../../state/appUpdate/store": { useUpdateDot: () => false },
      "../browsing/ChromeGlass": { ChromeGlass: Stub("ChromeGlass") },
      "../browsing/BarGlass": barGlassMod,
      "../browsing/barTint": { TintedBar: ({ children }: { children: unknown }) => children },
    };
    new Function("require", "module", "exports", "React", code)((s: string) => (s in mocks ? mocks[s] : baseRequire(s)), mod, mod.exports, runtime.react);
    const DeckHeader = mod.exports.DeckHeader as (props: Record<string, unknown>) => RenderedNode;

    deckTurn.prepareDeck({ tabId: "tab-1", order: ["tab-1"], revision: "0:" });
    deckTurn.takeDeckTurn();

    const tree = runtime.render(() =>
      (runtime.react.createElement as (t: unknown, p: Record<string, unknown>) => RenderedNode)(DeckHeader, {
        safeTop: 59,
        sides: { left: 38, right: 38 },
        privacy: { privateCount: 1 },
        hits: true,
      }),
    );

    return { tree, deckTurn };
  };

  const nativeHeader = runHeader(true);
  const nativeMore = findNodes(nativeHeader.tree, (el) => el.props?.testID === "deckHit-more")[0]!;
  const nativePrivacy = findNodes(nativeHeader.tree, (el) => el.props?.testID === "deckHit-privacy")[0]!;
  const nativeSpaces = findNodes(nativeHeader.tree, (el) => el.props?.testID === "deckHit-spaces")[0]!;
  (nativeSpaces.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 0, y: 4, width: 110, height: 36 } },
  });
  (nativePrivacy.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 236, y: 2, width: 40, height: 40 } },
  });
  (nativeMore.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 286, y: 2, width: 40, height: 40 } },
  });
  assert.deepEqual(nativeHeader.deckTurn.deckTurn.prepared.value?.controls.spaces, { left: 38, top: 69, right: 148, bottom: 105 });
  assert.deepEqual(nativeHeader.deckTurn.deckTurn.prepared.value?.controls.privacy, { left: 274, top: 67, right: 314, bottom: 107 });
  assert.deepEqual(nativeHeader.deckTurn.deckTurn.prepared.value?.controls.more, { left: 324, top: 67, right: 364, bottom: 107 });
  assert.equal(nativeHeader.deckTurn.pressDeckControl("more", 300, 87), false, "un-offset header tap fails");
  assert.equal(nativeHeader.deckTurn.pressDeckControl("more", 344, 87), true, "center header tap succeeds");

  const fallbackHeader = runHeader(false);
  const fallbackMore = findNodes(fallbackHeader.tree, (el) => el.props?.testID === "deckHit-more")[0]!;
  (fallbackMore.props.onLayout as (e: { nativeEvent: { layout: { x: number; y: number; width: number; height: number } } }) => void)({
    nativeEvent: { layout: { x: 324, y: 2, width: 40, height: 40 } },
  });
  assert.deepEqual(fallbackHeader.deckTurn.deckTurn.prepared.value?.controls.more, { left: 324, top: 67, right: 364, bottom: 107 });
  assert.equal(fallbackHeader.deckTurn.pressDeckControl("more", 344, 87), true, "fallback header center tap succeeds");
  assert.equal(fallbackHeader.deckTurn.pressDeckControl("more", 384, 87), false, "double-shifted header tap fails");
});
