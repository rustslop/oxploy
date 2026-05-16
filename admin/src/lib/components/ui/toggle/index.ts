import Root from "./toggle.svelte";
import { toggleVariants, type ToggleVariant, type ToggleSize } from "./toggle-variants.js";
import type { ToggleProps } from "./toggle.svelte";

export {
	Root,
	toggleVariants,
	type ToggleProps as Props,
	//
	Root as Toggle,
	type ToggleProps,
	type ToggleSize,
	type ToggleVariant,
};
