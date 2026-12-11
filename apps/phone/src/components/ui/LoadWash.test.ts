import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { createNativeLoadRevealTracker, watchNativeLoadReveal, type NativeLoadRevealShow } from "../../lib/loadWash.ts";

const UI_DIR = dirname(fileURLToPath(import.meta.url));
const LOAD_WASH_PATH = resolve(UI_DIR, "LoadWash.tsx");
const BAR_LOAD_WASH_PATH = resolve(UI_DIR, "../browsing/barLoadWash.ts");

type ElementNode = { type: unknown; props: Record<string, unknown> };

function createReactHarness() {
  const Fragment = Symbol("Fragment");
  const cleanups: (() => void)[] = [];
  const createElement = (type: unknown, props: Record<string, unknown> | null, ...children: unknown[]): ElementNode => ({
    type,
    props: {
      ...(props ?? {}),
      ...(children.length === 0 ? {} : { children: children.length === 1 ? children[0] : children }),
    },
  });
  return {
    react: {
      Fragment,
      createElement,
      useMemo: <T,>(factory: () => T) => factory(),
      useCallback: <T,>(fn: T) => fn,
      useRef: <T,>(current: T) => ({ current }),
      useEffect: (effect: () => void | (() => void)) => {
        const stop = effect();
        if (typeof stop === "function") cleanups.push(stop);
      },
    },
    cleanup: () => {
      for (const stop of cleanups.splice(0)) stop();
    },
  };
}

function loadModule(filePath: string, mocks: Record<string, unknown>, react: unknown): Record<string, unknown> {
  const source = readFileSync(filePath, "utf8");
  const transpiled = ts.transpileModule(source, {
    fileName: filePath,
    compilerOptions: { jsx: ts.JsxEmit.React, module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true },
  }).outputText;
  const fallbackRequire = createRequire(filePath);
  const exportsObj: Record<string, unknown> = {};
  const moduleObj = { exports: exportsObj };
  const customRequire = (specifier: string): unknown => (specifier in mocks ? mocks[specifier] : fallbackRequire(specifier));
  const fn = new Function("exports", "require", "module", "__filename", "__dirname", "React", transpiled);
  fn(exportsObj, customRequire, moduleObj, filePath, dirname(filePath), react);
  return moduleObj.exports as Record<string, unknown>;
}

const sampleValues = { pageId: "tab-1", fill: { value: 0.4 }, alpha: { value: 1 } };

function loadWashModule(native: boolean) {
  const { react } = createReactHarness();
  const View = Symbol("View");
  const AnimatedView = Symbol("AnimatedView");
  const PageLoadingLine = Symbol("PageLoadingLine");
  const mod = loadModule(
    LOAD_WASH_PATH,
    {
      react,
      "react-native": {
        StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 } },
        View,
      },
      "react-native-reanimated": {
        __esModule: true,
        default: { View: AnimatedView },
        useAnimatedStyle: (fn: () => unknown) => fn(),
        useSharedValue: <T,>(value: T) => ({ value }),
      },
      "@ardia/phone-native": {
        PageLoadingLine,
        pageLoadingIsNative: () => native,
      },
      "../../lib/color": { withAlpha: (color: string, alpha: number) => `${color}@${alpha}` },
      "./accentRoles": { spaceAccentFor: () => ({ spaceAccentInk: "accent-ink" }) },
      "./paletteTokens": { neutralAccent: { light: { fill: "neutral-light" }, dark: { fill: "neutral-dark" } } },
      "./theme": { useProfileLook: () => ({ isNeutral: false }) },
      "./tokens": {
        loadingLineLayout: { thickness: 8 / 3 },
        loadWashLayout: { feather: 28, accentAlpha: { light: 0.16, dark: 0.24 }, privateAlpha: { light: 0.08, dark: 0.12 }, materialAlpha: 0.16, materialPrivateAlpha: 0.1 },
      },
    },
    react,
  );
  return { mod, View, AnimatedView, PageLoadingLine };
}

test("LoadWash renders the native line on iPhone, DrawnLoadingLine on Android Glass, and SweepingWash on Material You", () => {
  const tint = { color: "primary-ink", alpha: 0.16 };

  const ios = loadWashModule(true);
  const LoadWashIOS = ios.mod.LoadWash as (props: Record<string, unknown>) => ElementNode;
  const nativeLine = LoadWashIOS({ values: sampleValues, tint, cornerRadius: 24, testID: "floatingBarLoadWash" });
  assert.equal(nativeLine.type, ios.PageLoadingLine);
  assert.equal(nativeLine.props.pageId, "tab-1");
  assert.equal(nativeLine.props.color, tint.color);
  assert.equal(nativeLine.props.cornerRadius, 24);
  assert.equal(nativeLine.props.pointerEvents, "none");

  const materialOnIOS = LoadWashIOS({ values: sampleValues, tint, cornerRadius: 9999, testID: "materialBarLoadWash", look: "wash" });
  assert.equal(typeof materialOnIOS.type, "function");
  const materialWashTree = (materialOnIOS.type as (props: Record<string, unknown>) => ElementNode)(materialOnIOS.props);
  assert.equal(materialWashTree.type, ios.View);
  assert.equal(materialWashTree.props.testID, "materialBarLoadWash");

  const android = loadWashModule(false);
  const LoadWashAndroid = android.mod.LoadWash as (props: Record<string, unknown>) => ElementNode;
  const glassLine = LoadWashAndroid({ values: sampleValues, tint, cornerRadius: 24, testID: "floatingBarLoadWash" });
  assert.equal(typeof glassLine.type, "function");
  const drawnLineTree = (glassLine.type as (props: Record<string, unknown>) => ElementNode)(glassLine.props);
  assert.equal(drawnLineTree.type, android.View);
  assert.equal(drawnLineTree.props.testID, "floatingBarLoadWash");
  const fillChild = drawnLineTree.props.children as ElementNode;
  assert.equal(fillChild.type, android.AnimatedView);
  assert.equal(fillChild.props.testID, "floatingBarLoadWashFill");

  const materialLine = LoadWashAndroid({ values: sampleValues, tint, cornerRadius: 9999, testID: "materialBarLoadWash", look: "wash" });
  assert.equal(typeof materialLine.type, "function");
  const sweepTree = (materialLine.type as (props: Record<string, unknown>) => ElementNode)(materialLine.props);
  assert.equal(sweepTree.type, android.View);
  assert.equal(sweepTree.props.testID, "materialBarLoadWash");
  const sweepFill = sweepTree.props.children as ElementNode;
  assert.equal(sweepFill.type, android.AnimatedView);
  assert.equal(Array.isArray(sweepFill.props.children), true);
});

test("materialWashTint uses primary for normal tabs and onSurface for Incognito tabs", () => {
  const { mod } = loadWashModule(false);
  const materialWashTint = mod.materialWashTint as (scheme: { primary: string; onSurface: string }, isPrivate: boolean) => { color: string; alpha: number };
  const scheme = { primary: "scheme-primary", onSurface: "scheme-surface" };
  assert.deepEqual(materialWashTint(scheme, false), { color: "scheme-primary", alpha: 0.16 });
  assert.deepEqual(materialWashTint(scheme, true), { color: "scheme-surface", alpha: 0.1 });
});

test("useBarLoadWash on iPhone counts normal loads past 120 ms once across re-subscribes and never counts Incognito, parked, or hidden tabs", () => {
  const listeners = new Map<string, NativeLoadRevealShow>();
  const counted: string[] = [];
  let now = 0;
  const pendingTimers: { due: number; run: () => void }[] = [];
  const advance = (ms: number) => {
    now += ms;
    while (true) {
      const next = pendingTimers.findIndex((entry) => entry.due <= now);
      if (next < 0) break;
      const [entry] = pendingTimers.splice(next, 1);
      entry!.run();
    }
  };
  const tracker = createNativeLoadRevealTracker();
  const harness = createReactHarness();
  const mod = loadModule(
    BAR_LOAD_WASH_PATH,
    {
      react: harness.react,
      "react-native-reanimated": {
        cancelAnimation: () => undefined,
        defineAnimation: () => 0,
        runOnJS: (fn: unknown) => fn,
        useSharedValue: <T,>(value: T) => ({ value }),
      },
      "../../lib/loadWash": {
        IDLE_WASH: {},
        IDLE_WASH_INPUT: {},
        stepWash: () => ({}),
        washRests: () => true,
        watchNativeLoadReveal: (tabId: string, subscribe: (show: NativeLoadRevealShow) => () => void, onReveal: () => void) =>
          watchNativeLoadReveal(
            tabId,
            subscribe,
            onReveal,
            {
              schedule: (run, ms) => {
                const entry = { due: now + ms, run };
                pendingTimers.push(entry);
                return entry;
              },
              cancel: (handle) => {
                const index = pendingTimers.indexOf(handle as { due: number; run: () => void });
                if (index >= 0) pendingTimers.splice(index, 1);
              },
            },
            tracker,
          ),
      },
      "../../state/app/launchFlags": { launchArguments: () => ({ loadFreeze: null }) },
      "../../state/browse/hooks": {
        watchPageLoad: (tabId: string, show: NativeLoadRevealShow) => {
          listeners.set(tabId, show);
          show(0.1, true, 0);
          return () => listeners.delete(tabId);
        },
      },
      "../../state/telemetry/telemetry": { countUsage: (field: string) => counted.push(field) },
      "../ui": { loadingLineIsNative: () => true, useReduceMotion: () => false },
    },
    harness.react,
  );
  const useBarLoadWash = mod.useBarLoadWash as (tabId: string, isPrivate: boolean, shown: boolean, counts?: boolean) => unknown;

  useBarLoadWash("private-tab", true, true, true);
  useBarLoadWash("parked-tab", false, true, false);
  useBarLoadWash("hidden-tab", false, false, true);
  assert.equal(listeners.size, 0);
  assert.equal(pendingTimers.length, 0);

  const values = useBarLoadWash("normal-tab", false, true, true) as { pageId: string } | null;
  assert.equal(values?.pageId, "normal-tab");
  assert.equal(listeners.has("normal-tab"), true);
  assert.equal(pendingTimers.length, 1);

  advance(119);
  assert.deepEqual(counted, []);
  advance(1);
  assert.deepEqual(counted, ["bar_load_washes"]);
  harness.cleanup();
  assert.equal(listeners.size, 0);

  useBarLoadWash("normal-tab", false, true, true);
  assert.equal(pendingTimers.length, 0);
  assert.deepEqual(counted, ["bar_load_washes"]);
  harness.cleanup();
  assert.equal(listeners.size, 0);
});
