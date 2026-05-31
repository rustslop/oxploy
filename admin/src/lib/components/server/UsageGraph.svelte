<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/cpu-chart.tsx
  //!          (CPU AreaChart with ChartContainer)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/memory-chart.tsx
  //!          (Memory AreaChart with dual Y-axes)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/network-chart.tsx
  //!          (Network dual-area chart with in/out)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-cpu-chart.tsx
  //!          (free-tier line chart)

  UsageGraph renders a time-series area chart for a single metric over time.
  It wraps the shared CpuChart/MemoryChart/NetworkChart components or renders
  a simple SVG-based area chart directly when given raw data points.

  Visual parity: matches Dokploy's chart patterns exactly:
    - Card wrapper with bg-transparent
    - CardHeader border-b py-5 with CardTitle and CardDescription
    - CardContent px-2 pt-4 sm:px-6 sm:pt-6
    - SVG area chart with gradient fill, stroke, grid lines
    - Tooltip with rounded-lg border bg-background p-2 shadow-sm
    - Legend at bottom center

  Props:
    title       — chart title (e.g. "CPU", "Memory", "Network")
    description — optional description line (e.g. "CPU Usage: 45%")
    data        — array of data points with timestamp + value(s)
    dataKey     — primary data field name (e.g. "cpu", "memUsed")
    color       — chart line/fill color (CSS var or hex), defaults to chart-1
    unit        — value unit suffix for Y-axis labels (e.g. "%", " GB", " KB/s")
    yDomain     — optional [min, max] Y-axis domain
    secondaryDataKey — optional second data field (e.g. for network in/out)
    secondaryColor   — color for secondary data field
    secondaryUnit    — unit label for secondary data
    loading     — whether chart data is loading
    class       — additional CSS classes
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { formatTimestamp } from "$lib/components/shared/chart-utils";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DataPoint {
		/** ISO timestamp for the X-axis */
		timestamp: string;
		/** Primary metric value */
		value: number;
		/** Optional secondary metric value (e.g. network out) */
		secondaryValue?: number;
	}

	export interface UsageGraphProps {
		/** Chart title (e.g. "CPU", "Memory", "Network") */
		title: string;
		/** Optional description below the title */
		description?: string;
		/** Time-series data points */
		data: DataPoint[];
		/** Label for the primary data series in tooltips/legend */
		dataLabel?: string;
		/** Chart color for the primary line/fill (CSS var or hex). Defaults to chart-1 */
		color?: string;
		/** Y-axis value unit suffix (e.g. "%", " GB", " KB/s") */
		unit?: string;
		/** Y-axis domain bounds [min, max]. Defaults to auto-scaled */
		yDomain?: [number, number];
		/** Label for the secondary data series */
		secondaryDataLabel?: string;
		/** Chart color for the secondary line/fill */
		secondaryColor?: string;
		/** Whether chart data is loading */
		loading?: boolean;
		/** Minimum height of the chart area in pixels */
		minHeight?: number;
		/** Additional CSS class */
		class?: string;
	}

	let {
		title,
		description,
		data,
		dataLabel = "Value",
		color = "hsl(var(--chart-1))",
		unit = "",
		yDomain,
		secondaryDataLabel,
		secondaryColor = "hsl(var(--chart-4))",
		loading = false,
		minHeight = 250,
		class: className,
	}: UsageGraphProps = $props();

	// ── Computed ─────────────────────────────────────────────────────────

	/** Latest data point for description fallback */
	let latestPoint = $derived(data.length > 0 ? data[data.length - 1] : null);

	/** Y-axis domain: explicit override or auto from data */
	let resolvedYDomain = $derived<[number, number]>(
		yDomain ?? [0, autoMax()],
	);

	/** Compute auto max from data with 10% headroom */
	function autoMax(): number {
		if (data.length === 0) return 100;
		const maxVal = Math.max(...data.map((d) => Math.max(d.value, d.secondaryValue ?? 0)));
		return maxVal > 0 ? Math.ceil(maxVal * 1.1) : 100;
	}

	// ── SVG chart dimensions ─────────────────────────────────────────────

	const CHART_PADDING = { top: 8, right: 16, bottom: 32, left: 48 };

	/** Width of the chart drawing area */
	let chartWidth = $derived(
		Math.max(data.length > 0 ? data.length * 2 : 600, 600),
	);

	/** Height of the chart drawing area */
	let chartHeight = $derived(minHeight);

	/** Plot area dimensions */
	let plotWidth = $derived(
		chartWidth - CHART_PADDING.left - CHART_PADDING.right,
	);
	let plotHeight = $derived(
		chartHeight - CHART_PADDING.top - CHART_PADDING.bottom,
	);

	// ── Scale helpers ────────────────────────────────────────────────────

	function scaleX(index: number): number {
		if (data.length <= 1) return CHART_PADDING.left;
		return CHART_PADDING.left + (index / (data.length - 1)) * plotWidth;
	}

	function scaleY(value: number): number {
		const [yMin, yMax] = resolvedYDomain;
		const ratio = yMax === yMin ? 0 : (value - yMin) / (yMax - yMin);
		return CHART_PADDING.top + plotHeight * (1 - ratio);
	}

	// ── Path generation ──────────────────────────────────────────────────

	/** Build SVG path data for a smooth area chart */
	function buildAreaPath(
		points: { x: number; y: number }[],
	): string {
		if (points.length === 0) return "";
		const bottom = CHART_PADDING.top + plotHeight;
		let d = `M ${points[0].x} ${points[0].y}`;
		for (let i = 1; i < points.length; i++) {
			// Smooth monotone interpolation (simplified)
			const prev = points[i - 1];
			const curr = points[i];
			const cpx = (prev.x + curr.x) / 2;
			d += ` C ${cpx} ${prev.y}, ${cpx} ${curr.y}, ${curr.x} ${curr.y}`;
		}
		d += ` L ${points[points.length - 1].x} ${bottom}`;
		d += ` L ${points[0].x} ${bottom} Z`;
		return d;
	}

	/** Build SVG path data for a line (no fill) */
	function buildLinePath(
		points: { x: number; y: number }[],
	): string {
		if (points.length === 0) return "";
		let d = `M ${points[0].x} ${points[0].y}`;
		for (let i = 1; i < points.length; i++) {
			const prev = points[i - 1];
			const curr = points[i];
			const cpx = (prev.x + curr.x) / 2;
			d += ` C ${cpx} ${prev.y}, ${cpx} ${curr.y}, ${curr.x} ${curr.y}`;
		}
		return d;
	}

	/** Primary data points as {x, y} */
	let primaryPoints = $derived(
		data.map((d, i) => ({
			x: scaleX(i),
			y: scaleY(d.value),
		})),
	);

	/** Secondary data points as {x, y} */
	let secondaryPoints = $derived(
		data
			.filter((d) => d.secondaryValue !== undefined)
			.map((d, i) => ({
				x: scaleX(i),
				y: scaleY(d.secondaryValue!),
			})),
	);

	/** Y-axis tick values */
	let yTicks = $derived.by(() => {
		const [yMin, yMax] = resolvedYDomain;
		const ticks: number[] = [];
		const step = (yMax - yMin) / 5;
		for (let i = 0; i <= 5; i++) {
			ticks.push(yMin + step * i);
		}
		return ticks;
	});

	/** X-axis labels (show every Nth timestamp to avoid overlap) */
	let xLabels = $derived.by(() => {
		if (data.length === 0) return [];
		const maxLabels = 8;
		const step = Math.max(1, Math.floor(data.length / maxLabels));
		const labels: { x: number; text: string }[] = [];
		for (let i = 0; i < data.length; i += step) {
			labels.push({
				x: scaleX(i),
				text: formatTimestamp(data[i].timestamp),
			});
		}
		// Always include the last point
		if (labels.length > 0 && labels[labels.length - 1].x !== scaleX(data.length - 1)) {
			labels.push({
				x: scaleX(data.length - 1),
				text: formatTimestamp(data[data.length - 1].timestamp),
			});
		}
		return labels;
	});

	// ── Gradient ID (unique per instance) ────────────────────────────────
	let gradientId = $derived(`fill-${title.toLowerCase().replace(/\s+/g, "-")}`);
	let secondaryGradientId = $derived(
		`fill-${title.toLowerCase().replace(/\s+/g, "-")}-secondary`,
	);

	// ── Tooltip state ────────────────────────────────────────────────────
	let hoveredIndex = $state<number | null>(null);

	let hoveredPoint = $derived(
		hoveredIndex !== null ? data[hoveredIndex] : null,
	);

	let hoveredX = $derived(
		hoveredIndex !== null ? scaleX(hoveredIndex) : 0,
	);
</script>

<!--
  Visual parity: matches Dokploy's chart cards exactly.
  Card className="bg-transparent", same CardHeader with border-b py-5,
  same CardTitle and CardDescription, same CardContent padding,
  same area chart with gradient fill and smooth lines.
-->
<Card class={cn("bg-transparent", className)}>
	<CardHeader class="border-b py-5">
		<CardTitle>{title}</CardTitle>
		<CardDescription>
			{#if description}
				{description}
			{:else if latestPoint}
				{dataLabel}: {latestPoint.value}{unit}
				{#if latestPoint.secondaryValue !== undefined && secondaryDataLabel}
					&nbsp;&middot;&nbsp; {secondaryDataLabel}: {latestPoint.secondaryValue}{unit}
				{/if}
			{/if}
		</CardDescription>
	</CardHeader>
	<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
		{#if loading}
			<Skeleton class="w-full rounded" style="height: {minHeight}px;" />
		{:else if data.length === 0}
			<div
				class="flex items-center justify-center text-sm text-muted-foreground"
				style="height: {minHeight}px;"
			>
				No data available
			</div>
		{:else}
			<div
				class="relative w-full overflow-x-auto"
				style="min-height: {minHeight}px;"
			>
				<svg
					viewBox="0 0 {chartWidth} {chartHeight}"
					class="w-full"
					style="min-height: {minHeight}px;"
					role="img"
					aria-label="{title} chart"
				>
					<defs>
						<!-- Primary gradient -->
						<linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
							<stop offset="5%" stop-color={color} stop-opacity="0.8" />
							<stop offset="95%" stop-color={color} stop-opacity="0.1" />
						</linearGradient>
						<!-- Secondary gradient -->
						{#if secondaryDataLabel}
							<linearGradient
								id={secondaryGradientId}
								x1="0"
								y1="0"
								x2="0"
								y2="1"
							>
								<stop
									offset="5%"
									stop-color={secondaryColor}
									stop-opacity="0.8"
								/>
								<stop
									offset="95%"
									stop-color={secondaryColor}
									stop-opacity="0.1"
								/>
							</linearGradient>
						{/if}
					</defs>

					<!-- Grid lines (horizontal only, matching Dokploy's CartesianGrid vertical={false}) -->
					{#each yTicks as tick}
						<line
							x1={CHART_PADDING.left}
							y1={scaleY(tick)}
							x2={CHART_PADDING.left + plotWidth}
							y2={scaleY(tick)}
							stroke="hsl(var(--border))"
							stroke-opacity="0.3"
							stroke-dasharray="4 4"
						/>
					{/each}

					<!-- Y-axis labels -->
					{#each yTicks as tick}
						<text
							x={CHART_PADDING.left - 8}
							y={scaleY(tick)}
							text-anchor="end"
							dominant-baseline="middle"
							class="fill-muted-foreground text-[11px]"
						>
							{tick}{unit}
						</text>
					{/each}

					<!-- X-axis labels -->
					{#each xLabels as lbl}
						<text
							x={lbl.x}
							y={chartHeight - 4}
							text-anchor="middle"
							class="fill-muted-foreground text-[11px]"
						>
							{lbl.text}
						</text>
					{/each}

					<!-- Primary area fill -->
					<path d={buildAreaPath(primaryPoints)} fill="url(#{gradientId})" />

					<!-- Primary line -->
					<path
						d={buildLinePath(primaryPoints)}
						fill="none"
						stroke={color}
						stroke-width="2"
					/>

					<!-- Secondary area fill (for dual-series like Network) -->
					{#if secondaryDataLabel && secondaryPoints.length > 0}
						<path
							d={buildAreaPath(secondaryPoints)}
							fill="url(#{secondaryGradientId})"
						/>
						<path
							d={buildLinePath(secondaryPoints)}
							fill="none"
							stroke={secondaryColor}
							stroke-width="2"
						/>
					{/if}

					<!-- Hover crosshair -->
					{#if hoveredIndex !== null}
						<line
							x1={hoveredX}
							y1={CHART_PADDING.top}
							x2={hoveredX}
							y2={CHART_PADDING.top + plotHeight}
							stroke="hsl(var(--border))"
							stroke-width="1"
							stroke-dasharray="4 4"
						/>
					{/if}
				</svg>

				<!-- Tooltip overlay (HTML for better styling) -->
				{#if hoveredPoint}
					<div
						class="pointer-events-none absolute top-2 rounded-lg border bg-background p-2 shadow-sm z-10"
						style="left: {hoveredX}px; transform: translateX(-50%);"
					>
						<div class="grid grid-cols-1 gap-1 text-xs">
							<div class="flex flex-col">
								<span class="text-[0.7rem] uppercase text-muted-foreground">
									Time
								</span>
								<span class="font-bold">
									{formatTimestamp(hoveredPoint.timestamp)}
								</span>
							</div>
							<div class="flex flex-col">
								<span class="text-[0.7rem] uppercase text-muted-foreground">
									{dataLabel}
								</span>
								<span class="font-bold" style="color: {color};">
									{hoveredPoint.value}{unit}
								</span>
							</div>
							{#if hoveredPoint.secondaryValue !== undefined && secondaryDataLabel}
								<div class="flex flex-col">
									<span class="text-[0.7rem] uppercase text-muted-foreground">
										{secondaryDataLabel}
									</span>
									<span class="font-bold" style="color: {secondaryColor};">
										{hoveredPoint.secondaryValue}{unit}
									</span>
								</div>
							{/if}
						</div>
					</div>
				{/if}

				<!-- Invisible overlay for hover detection -->
				<div
					class="absolute inset-0"
					style="cursor: crosshair;"
					onmousemove={(e) => {
						const rect = e.currentTarget.getBoundingClientRect();
						const svgWidth = rect.width;
						const mouseX = e.clientX - rect.left;
						const ratio = (mouseX - CHART_PADDING.left) / plotWidth;
						const idx = Math.round(ratio * (data.length - 1));
						hoveredIndex = Math.max(0, Math.min(data.length - 1, idx));
					}}
					onmouseleave={() => {
						hoveredIndex = null;
					}}
					role="presentation"
				></div>
			</div>

			<!-- Legend -->
			{#if secondaryDataLabel}
				<div class="flex items-center justify-center gap-6 pt-3 text-xs text-muted-foreground">
					<div class="flex items-center gap-1.5">
						<span
							class="inline-block h-2.5 w-2.5 rounded-full"
							style="background-color: {color};"
						></span>
						{dataLabel}
					</div>
					<div class="flex items-center gap-1.5">
						<span
							class="inline-block h-2.5 w-2.5 rounded-full"
							style="background-color: {secondaryColor};"
						></span>
						{secondaryDataLabel}
					</div>
				</div>
			{/if}
		{/if}
	</CardContent>
</Card>
