/**
 * //! Maps to: dokploy/apps/dokploy/components/ui/number-input.tsx (converter logic)
 *
 * Unit converter interface and factory for NumberInputWithSteps.
 * Extracted into a .ts file so the type can be imported by other components.
 */

export interface UnitConverter {
	toValue: (raw: string | undefined) => number;
	fromValue: (value: number) => string;
	formatDisplay: (value: number) => string;
}

const formatNumber = (value: number, decimals = 2): string =>
	Number.isInteger(value) ? String(value) : value.toFixed(decimals);

export const cpuConverter: UnitConverter = {
	toValue: (raw: string | undefined): number => {
		if (!raw) return 0;
		const value = Number.parseInt(raw, 10);
		return Number.isNaN(value) ? 0 : value / 1_000_000_000;
	},
	fromValue: (value: number): string =>
		value <= 0 ? "" : String(Math.round(value * 1_000_000_000)),
	formatDisplay: (cpu: number): string =>
		cpu <= 0 ? "" : `${formatNumber(cpu)} CPU`,
};

export const memoryConverter: UnitConverter = {
	toValue: (raw: string | undefined): number => {
		if (!raw) return 0;
		const value = Number.parseInt(raw, 10);
		return Number.isNaN(value) ? 0 : value / (1024 * 1024);
	},
	fromValue: (value: number): string =>
		value <= 0 ? "" : String(Math.round(value * 1024 * 1024)),
	formatDisplay: (mb: number): string => {
		if (mb <= 0) return "";
		return mb >= 1024
			? `${formatNumber(mb / 1024)} GB`
			: `${formatNumber(mb)} MB`;
	},
};
