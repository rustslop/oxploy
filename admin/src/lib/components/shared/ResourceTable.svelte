<script lang="ts" module>
	import type { Snippet } from "svelte";
	import type { House } from "lucide-svelte";

	/** One column of a `ResourceTable`. */
	export type Column<Row> = {
		label: string;
		/** The text of a cell. An empty text, `null` and `undefined` are shown as an em dash. */
		value: (row: Row) => string | number | null | undefined;
		/** Classes of every cell of the column, such as `font-mono text-xs`. */
		class?: string;
		/** An icon, as `lucide-svelte` gives one, before the text of every cell of the column. */
		icon?: (row: Row) => typeof House;
	};
</script>

<script lang="ts" generics="Row extends { id: string | number }">
	import { Button } from "$lib/components/ui/button";

	let {
		columns,
		rows,
		loading = false,
		error = null,
		emptyText = "Nothing here yet.",
		onRetry,
		actions,
	}: {
		columns: Column<Row>[];
		/** The rows; `null` or `undefined` until they are read. */
		rows: Row[] | null | undefined;
		loading?: boolean;
		/** Why the rows could not be read; it is shown in place of the table. */
		error?: string | null;
		/** Shown in place of the table when there is no row. */
		emptyText?: string;
		/** Reads the rows again; given, the error offers a Retry button. */
		onRetry?: () => void;
		/** The actions of one row. Given, the table ends with a right-aligned column that holds them. */
		actions?: Snippet<[Row]>;
	} = $props();
</script>

{#if loading}
	<p role="status" class="py-12 text-center text-sm text-muted-foreground">Loading…</p>
{:else if error}
	<div role="alert" class="flex flex-col items-center justify-center gap-3 py-12 text-center">
		<p class="text-sm text-destructive">{error}</p>
		{#if onRetry}
			<Button variant="outline" onclick={onRetry}>Retry</Button>
		{/if}
	</div>
{:else if !rows?.length}
	<p class="py-12 text-center text-sm text-muted-foreground">{emptyText}</p>
{:else}
	<div class="rounded-xl border overflow-x-auto">
		<table class="w-full text-sm">
			<thead>
				<tr class="border-b bg-muted/50">
					{#each columns as column (column.label)}
						<th scope="col" class="text-left px-5 py-3 font-medium text-muted-foreground">{column.label}</th>
					{/each}
					{#if actions}
						<th scope="col" class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
					{/if}
				</tr>
			</thead>
			<tbody class="divide-y">
				{#each rows as row (row.id)}
					<tr class="hover:bg-muted/40">
						{#each columns as column (column.label)}
							{@const cell = column.value(row)}
							{@const text = cell === null || cell === undefined || cell === "" ? "—" : cell}
							<td class="px-5 py-3 {column.class ?? ''}">
								{#if column.icon}
									{@const Icon = column.icon(row)}
									<span class="inline-flex items-center gap-2">
										<Icon class="size-4 shrink-0 text-muted-foreground" />
										{text}
									</span>
								{:else}
									{text}
								{/if}
							</td>
						{/each}
						{#if actions}
							<td class="px-5 py-3 text-right">
								<div class="flex justify-end gap-1">{@render actions(row)}</div>
							</td>
						{/if}
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}
