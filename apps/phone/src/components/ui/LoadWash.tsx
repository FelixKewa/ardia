import { useMemo } from "react";
import { StyleSheet, View, type LayoutChangeEvent } from "react-native";
import Animated, { useAnimatedStyle, useSharedValue, type SharedValue } from "react-native-reanimated";
import { PageLoadingLine, pageLoadingIsNative } from "@ardia/phone-native";
import { withAlpha } from "../../lib/color";
import type { MaterialScheme } from "../../lib/material/schemes";
import { spaceAccentFor } from "./accentRoles";
import { neutralAccent } from "./paletteTokens";
import { useProfileLook } from "./theme";
import { loadingLineLayout, loadWashLayout } from "./tokens";

export type LoadWashValues = { pageId: string; fill: SharedValue<number>; alpha: SharedValue<number> };

export type WashTint = { color: string; alpha: number };

export type LoadLook = "line" | "wash";

export const loadingLineIsNative = () => pageLoadingIsNative();

export function useWashTint(incognito: boolean, dark: boolean): WashTint {
  const look = useProfileLook();
  return useMemo(() => {
    if (incognito) return { color: (dark ? neutralAccent.dark : neutralAccent.light).fill, alpha: dark ? loadWashLayout.privateAlpha.dark : loadWashLayout.privateAlpha.light };
    return { color: spaceAccentFor(look, dark).spaceAccentInk, alpha: dark ? loadWashLayout.accentAlpha.dark : loadWashLayout.accentAlpha.light };
  }, [look, incognito, dark]);
}

export const materialWashTint = (scheme: MaterialScheme, isPrivate: boolean): WashTint =>
  isPrivate ? { color: scheme.onSurface, alpha: loadWashLayout.materialPrivateAlpha } : { color: scheme.primary, alpha: loadWashLayout.materialAlpha };

export function LoadWash({ values, tint, cornerRadius, testID, look = "line" }: { values: LoadWashValues; tint: WashTint; cornerRadius: number; testID: string; look?: LoadLook }) {
  if (look === "wash") return <SweepingWash values={values} tint={tint} cornerRadius={cornerRadius} testID={testID} />;
  if (loadingLineIsNative()) return <PageLoadingLine testID={testID} pageId={values.pageId} color={tint.color} cornerRadius={cornerRadius} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={styles.fill} />;
  return <DrawnLoadingLine values={values} tint={tint} cornerRadius={cornerRadius} testID={testID} />;
}

function DrawnLoadingLine({ values, tint, cornerRadius, testID }: { values: LoadWashValues; tint: WashTint; cornerRadius: number; testID: string }) {
  const { fill, alpha } = values;
  const line = useAnimatedStyle(() => ({ opacity: alpha.value, transform: [{ scaleX: fill.value }] }));
  return (
    <View testID={testID} collapsable={false} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.clip, { borderRadius: cornerRadius }]}>
      <Animated.View testID={`${testID}Fill`} collapsable={false} style={[styles.line, { backgroundColor: tint.color }, line]} />
    </View>
  );
}

function SweepingWash({ values, tint, cornerRadius, testID }: { values: LoadWashValues; tint: WashTint; cornerRadius: number; testID: string }) {
  const { fill, alpha } = values;
  const width = useSharedValue(0);
  const measured = ({ nativeEvent: { layout } }: LayoutChangeEvent) => {
    width.value = layout.width;
  };
  const strip = useAnimatedStyle(() => {
    const across = width.value;
    return { opacity: across > 0 ? alpha.value : 0, transform: [{ translateX: (fill.value - 1) * (across + loadWashLayout.feather) }] };
  });
  const solid = withAlpha(tint.color, tint.alpha);
  const feather = useMemo(() => ({ experimental_backgroundImage: `linear-gradient(to right, ${solid}, ${withAlpha(tint.color, 0)})` }), [solid, tint.color]);
  return (
    <View testID={testID} collapsable={false} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" onLayout={measured} style={[styles.clip, { borderRadius: cornerRadius }]}>
      <Animated.View testID={`${testID}Fill`} collapsable={false} style={[styles.strip, strip]}>
        <View style={[styles.solid, { backgroundColor: solid }]} />
        <View style={[styles.feather, feather]} />
      </Animated.View>
    </View>
  );
}

const styles = StyleSheet.create({
  fill: StyleSheet.absoluteFill,
  clip: { ...StyleSheet.absoluteFill, overflow: "hidden", borderCurve: "continuous" },
  line: { position: "absolute", left: 0, right: 0, bottom: 0, height: loadingLineLayout.thickness, transformOrigin: "left" },
  strip: { position: "absolute", top: 0, bottom: 0, left: 0, right: -loadWashLayout.feather, flexDirection: "row" },
  solid: { flex: 1 },
  feather: { width: loadWashLayout.feather },
});
