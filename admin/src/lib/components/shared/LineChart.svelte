<script lang="ts">
	// J-36: svelte-chartjs's Chart.svelte deep-clones its `data`/`options`
	// props with `$state.snapshot()` on every update. Chart.js options carry
	// function callbacks (ticks.callback, tooltip label), which are
	// uncloneable — in dev Svelte emits a `state_snapshot_uncloneable` warning
	// per function per chart per update (12+ on first paint, 32+ within
	// seconds while polling). This local wrapper instantiates Chart.js
	// directly and updates props WITHOUT snapshotting: props are read
	// untracked/cloned-free, so callbacks never pass through a reactive
	// proxy clone. Rendered output is identical (same Chart.js construction).
	import { onDestroy } from "svelte";
	import {
		Chart as ChartJS,
		LineController,
		LineElement,
		PointElement,
		LinearScale,
		CategoryScale,
		Filler,
		Tooltip,
		Legend,
		Title,
		type Chart,
		type ChartData,
		type ChartOptions,
	} from "chart.js";

	// Self-sufficient registration: Chart.register is idempotent, and the
	// component must not rely on the consumer page having registered
	// controllers (module-instance mismatches would throw
	// `"line" is not a registered controller` at construction).
	ChartJS.register(
		LineController,
		LineElement,
		PointElement,
		LinearScale,
		CategoryScale,
		Filler,
		Tooltip,
		Legend,
		Title,
	);

	let {
		data,
		options,
	}: {
		data: ChartData<"line">;
		options: ChartOptions<"line">;
	} = $props();

	let canvas: HTMLCanvasElement | undefined = $state();
	let chart: Chart<"line"> | null = null;

	// Construct on first run (once the canvas binding is set) and refresh on
	// every subsequent data/options change. Reading `canvas`/`data`/`options`
	// inside the effect is what makes it rerun; nothing is deep-cloned.
	$effect(() => {
		const canvasEl = canvas;
		const chartData = data;
		const chartOptions = options;
		if (!canvasEl) return;
		if (!chart) {
			chart = new ChartJS(canvasEl, {
				type: "line",
				data: chartData,
				options: chartOptions,
			});
		} else {
			chart.data = chartData;
			if (chart.options && chartOptions) {
				Object.assign(chart.options, chartOptions);
			}
			chart.update();
		}
	});

	onDestroy(() => {
		chart?.destroy();
		chart = null;
	});
</script>

<canvas bind:this={canvas}></canvas>
