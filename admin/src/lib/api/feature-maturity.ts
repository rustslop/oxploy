import { apiFetch } from "./client";
import type { components } from "./generated";

/** One feature of the registry of maturity labels, as `GET /settings/feature-maturity` lists it (PLT-026). */
export type FeatureMaturity = components["schemas"]["FeatureMaturity"];

let registry: Promise<FeatureMaturity[]> | null = null;

/**
 * The entry of the registry for `key`: `null` for a feature it does not list, or while it cannot be read.
 * The registry is read once per page load, and a read that fails is not kept, so the next label tries again.
 */
export function featureMaturityOf(key: string): Promise<FeatureMaturity | null> {
	registry ??= apiFetch<components["schemas"]["FeatureMaturityList"]>("/settings/feature-maturity")
		.then((list) => (Array.isArray(list.features) ? list.features : []))
		.catch(() => {
			registry = null;
			return [];
		});
	return registry.then((features) => features.find((entry) => entry.key === key) ?? null);
}
