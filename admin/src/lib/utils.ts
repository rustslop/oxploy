import { twMerge } from "tailwind-merge";

/**
 * Merge Tailwind CSS class names with deduplication via tailwind-merge.
 * Accepts any combination of strings, numbers, booleans, nulls, undefineds, and arrays thereof.
 */
export function cn(...inputs: unknown[]): string {
	return twMerge(
		inputs
			.flat(Infinity)
			.filter((c): c is string | number => typeof c === "string" || typeof c === "number")
			.join(" "),
	);
}

/**
 * Props type helper: adds an optional `ref` bindable property.
 * Uses `any` constraint to avoid `HTMLAttributes` index signature issues with strict TS.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export type WithElementRef<T extends Record<string, any>> = T & {
	ref?: HTMLElement | null;
};

/**
 * Strips the `children` key from a props type.
 */
export type WithoutChildren<T> = Omit<T, "children">;

/**
 * Strips the `child` key from a props type.
 */
export type WithoutChild<T> = Omit<T, "child">;

/**
 * Strips both `children` and `child` keys from a props type.
 */
export type WithoutChildrenOrChild<T> = Omit<T, "children" | "child">;
