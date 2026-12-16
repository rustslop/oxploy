<script lang="ts">
	import { onMount } from "svelte";
	import { apiFetch } from "$lib/api/client";
	import { Card, CardHeader, CardTitle, CardContent } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Badge } from "$lib/components/ui/badge";

	let { engine, serviceId }: { engine: string; serviceId: string } = $props();

	const isMongo = engine === "mongo";
	const isRedis = ["redis", "keydb", "dragonfly", "valkey"].includes(engine);

	let error = $state("");
	let busy = $state(false);

	// SQL browser state
	interface SchemaTable { schema: string; table: string }
	interface ColumnInfo { name: string; data_type: string; nullable: boolean; default: string | null }
	interface TableData { columns: string[]; rows: (string | null)[][]; truncated: boolean }
	interface QueryResult { access: string; columns: string[]; rows: (string | null)[][]; truncated: boolean; rows_affected: number | null; duration_ms: number }

	let schemas = $state<SchemaTable[]>([]);
	let schemaName = $state("public");
	let tableName = $state("");
	let structure = $state<ColumnInfo[]>([]);
	let tableData = $state<TableData | null>(null);
	let sqlText = $state("SELECT 1");
	let queryResult = $state<QueryResult | null>(null);
	let pkColumn = $state("id");
	let pkValue = $state("");
	let changesText = $state("{}");
	let valuesText = $state("{}");

	// Mongo state
	let mongoDb = $state("admin");
	let collections = $state<string[]>([]);
	let collectionName = $state("");
	let documents = $state<unknown>(null);
	let documentCount = $state<number | null>(null);
	let mongoScript = $state("db.getCollectionNames()");
	let mongoOutput = $state("");

	// Redis state
	let redisPattern = $state("*");
	let redisCursor = $state("0");
	let redisKeys = $state<string[]>([]);
	let keyDetail = $state<Record<string, unknown> | null>(null);
	let redisCommand = $state("PING");
	let redisOutput = $state("");
	let monitorLines = $state<string[]>([]);

	function messageOf(e: unknown): string {
		return e instanceof Error ? e.message : String(e);
	}

	async function run<T>(action: () => Promise<T>): Promise<T | null> {
		busy = true;
		error = "";
		try {
			return await action();
		} catch (e) {
			error = messageOf(e);
			return null;
		} finally {
			busy = false;
		}
	}

	async function loadSchemas() {
		const result = await run(() => apiFetch<SchemaTable[]>("/" + engine + "/" + serviceId + "/browser/schemas"));
		if (result) schemas = result;
	}

	async function openTable() {
		const structureResult = await run(() =>
			apiFetch<ColumnInfo[]>("/" + engine + "/" + serviceId + "/browser/table?schema=" + encodeURIComponent(schemaName) + "&table=" + encodeURIComponent(tableName)),
		);
		if (structureResult) structure = structureResult;
		const rowsResult = await run(() =>
			apiFetch<TableData>("/" + engine + "/" + serviceId + "/browser/rows?schema=" + encodeURIComponent(schemaName) + "&table=" + encodeURIComponent(tableName)),
		);
		if (rowsResult) tableData = rowsResult;
	}

	async function runSql() {
		const result = await run(() =>
			apiFetch<QueryResult>("/" + engine + "/" + serviceId + "/browser/query", {
				method: "POST",
				body: JSON.stringify({ sql: sqlText }),
			}),
		);
		if (result) queryResult = result;
	}

	function parseJsonObject(text: string): Record<string, unknown> {
		const parsed: unknown = JSON.parse(text);
		if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
			throw new Error("expected a JSON object");
		}
		return parsed as Record<string, unknown>;
	}

	async function rowEdit(action: "update" | "insert" | "delete") {
		let body: Record<string, unknown>;
		try {
			body = {
				schema: schemaName,
				table: tableName,
				primary_key: action === "insert" ? {} : { [pkColumn]: pkValue },
				changes: action === "update" ? parseJsonObject(changesText) : {},
				values: action === "insert" ? parseJsonObject(valuesText) : {},
			};
		} catch (e) {
			error = messageOf(e);
			return;
		}
		const result = await run(() =>
			apiFetch<unknown>("/" + engine + "/" + serviceId + "/browser/rows/" + action, {
				method: "POST",
				body: JSON.stringify(body),
			}),
		);
		if (result !== null) await openTable();
	}

	async function loadCollections() {
		const result = await run(() =>
			apiFetch<string[]>("/" + engine + "/" + serviceId + "/mongo/collections?database=" + encodeURIComponent(mongoDb)),
		);
		if (result) collections = result;
	}

	async function loadDocuments() {
		const result = await run(() =>
			apiFetch<Record<string, unknown>>(
				"/" + engine + "/" + serviceId + "/mongo/documents?database=" + encodeURIComponent(mongoDb) + "&collection=" + encodeURIComponent(collectionName),
			),
		);
		if (result) {
			documents = result.documents ?? null;
			documentCount = typeof result.count === "number" ? result.count : null;
		}
	}

	async function runMongo() {
		const result = await run(() =>
			apiFetch<{ output: string }>("/" + engine + "/" + serviceId + "/mongo/run", {
				method: "POST",
				body: JSON.stringify({ database: mongoDb, script: mongoScript }),
			}),
		);
		if (result) mongoOutput = result.output;
	}

	async function scanKeys(reset: boolean) {
		const cursor = reset ? "0" : redisCursor;
		const result = await run(() =>
			apiFetch<{ cursor: string; keys: string[] }>(
				"/" + engine + "/" + serviceId + "/redis/keys?cursor=" + encodeURIComponent(cursor) + "&pattern=" + encodeURIComponent(redisPattern),
			),
		);
		if (result) {
			redisCursor = result.cursor;
			redisKeys = reset ? result.keys : [...redisKeys, ...result.keys];
		}
	}

	async function openKey(key: string) {
		const result = await run(() =>
			apiFetch<Record<string, unknown>>("/" + engine + "/" + serviceId + "/redis/keys/" + encodeURIComponent(key)),
		);
		if (result) keyDetail = result;
	}

	async function runRedis() {
		const result = await run(() =>
			apiFetch<{ output: string }>("/" + engine + "/" + serviceId + "/redis/run", {
				method: "POST",
				body: JSON.stringify({ command: redisCommand }),
			}),
		);
		if (result) redisOutput = result.output;
	}

	async function runMonitor() {
		const result = await run(() =>
			apiFetch<{ lines: string[] }>("/" + engine + "/" + serviceId + "/redis/monitor?seconds=10"),
		);
		if (result) monitorLines = result.lines;
	}

	onMount(() => {
		if (isMongo) void loadCollections();
		else if (isRedis) void scanKeys(true);
		else void loadSchemas();
	});
</script>

<div class="space-y-4">
	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{/if}

	{#if isMongo}
		<Card>
			<CardHeader><CardTitle>Collections</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<div class="flex gap-2">
					<Input bind:value={mongoDb} placeholder="database" />
					<Button variant="outline" disabled={busy} onclick={() => void loadCollections()}>List collections</Button>
				</div>
				<div class="flex flex-wrap gap-2">
					{#each collections as name}
						<Button variant={name === collectionName ? "default" : "outline"} onclick={() => { collectionName = name; void loadDocuments(); }}>{name}</Button>
					{/each}
				</div>
				{#if documentCount !== null}<p class="text-sm">Documents: {documentCount}</p>{/if}
				{#if documents !== null}<pre class="overflow-auto text-xs">{JSON.stringify(documents, null, 2)}</pre>{/if}
			</CardContent>
		</Card>
		<Card>
			<CardHeader><CardTitle>mongosh</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<Label for="mongo-script">Script</Label>
				<Textarea id="mongo-script" bind:value={mongoScript} rows={4} />
				<Button disabled={busy} onclick={() => void runMongo()}>Run</Button>
				{#if mongoOutput}<pre class="whitespace-pre-wrap text-xs">{mongoOutput}</pre>{/if}
			</CardContent>
		</Card>
	{:else if isRedis}
		<Card>
			<CardHeader><CardTitle>Keys</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<div class="flex gap-2">
					<Input bind:value={redisPattern} placeholder="pattern, for example user:*" />
					<Button variant="outline" disabled={busy} onclick={() => void scanKeys(true)}>Scan</Button>
					{#if redisCursor !== "0"}<Button variant="outline" disabled={busy} onclick={() => void scanKeys(false)}>Next page</Button>{/if}
				</div>
				<div class="flex flex-wrap gap-2">
					{#each redisKeys as key}
						<Button variant="outline" onclick={() => void openKey(key)}>{key}</Button>
					{/each}
				</div>
				{#if keyDetail}
					<pre class="overflow-auto text-xs">{JSON.stringify(keyDetail, null, 2)}</pre>
				{/if}
			</CardContent>
		</Card>
		<Card>
			<CardHeader><CardTitle>Command runner and monitor</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<Label for="redis-command">Command</Label>
				<Input id="redis-command" bind:value={redisCommand} />
				<div class="flex gap-2">
					<Button disabled={busy} onclick={() => void runRedis()}>Run</Button>
					<Button variant="outline" disabled={busy} onclick={() => void runMonitor()}>Monitor 10 seconds</Button>
				</div>
				{#if redisOutput}<pre class="whitespace-pre-wrap text-xs">{redisOutput}</pre>{/if}
				{#if monitorLines.length}
					<pre class="max-h-64 overflow-auto whitespace-pre-wrap text-xs">{monitorLines.join("\n")}</pre>
				{/if}
			</CardContent>
		</Card>
	{:else}
		<Card>
			<CardHeader><CardTitle>Tables</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<div class="flex gap-2">
					<Input bind:value={schemaName} placeholder="schema" />
					<Input bind:value={tableName} placeholder="table" />
					<Button variant="outline" disabled={busy || !tableName} onclick={() => void openTable()}>Open</Button>
				</div>
				<div class="flex flex-wrap gap-2">
					{#each schemas as entry}
						<Button
							variant="outline"
							onclick={() => { schemaName = entry.schema; tableName = entry.table; void openTable(); }}
						>{entry.schema}.{entry.table}</Button>
					{/each}
				</div>
				{#if structure.length}
					<div class="overflow-auto">
						<table class="w-full text-sm">
							<thead><tr><th class="text-left">Column</th><th class="text-left">Type</th><th class="text-left">Nullable</th></tr></thead>
							<tbody>
								{#each structure as column}
									<tr><td>{column.name}</td><td>{column.data_type}</td><td>{column.nullable ? "yes" : "no"}</td></tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
				{#if tableData}
					<div class="overflow-auto">
						<table class="w-full text-sm">
							<thead><tr>{#each tableData.columns as column}<th class="text-left">{column}</th>{/each}</tr></thead>
							<tbody>
								{#each tableData.rows as row}
									<tr>{#each row as cell}<td>{cell ?? ""}</td>{/each}</tr>
								{/each}
							</tbody>
						</table>
					</div>
					{#if tableData.truncated}<Badge variant="secondary">more rows than shown</Badge>{/if}
				{/if}
			</CardContent>
		</Card>

		<Card>
			<CardHeader><CardTitle>Edit a row</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<div class="flex gap-2">
					<Input bind:value={pkColumn} placeholder="primary key column" />
					<Input bind:value={pkValue} placeholder="primary key value" />
				</div>
				<Label for="row-changes">Changes (JSON object)</Label>
				<Textarea id="row-changes" bind:value={changesText} rows={2} />
				<Label for="row-values">Values for insert (JSON object)</Label>
				<Textarea id="row-values" bind:value={valuesText} rows={2} />
				<div class="flex gap-2">
					<Button disabled={busy || !tableName} onclick={() => void rowEdit("update")}>Update</Button>
					<Button variant="outline" disabled={busy || !tableName} onclick={() => void rowEdit("insert")}>Insert</Button>
					<Button variant="destructive" disabled={busy || !tableName} onclick={() => void rowEdit("delete")}>Delete</Button>
				</div>
			</CardContent>
		</Card>

		<Card>
			<CardHeader><CardTitle>SQL runner</CardTitle></CardHeader>
			<CardContent class="space-y-3">
				<Label for="sql-runner">One statement, 15 second timeout, 1,000 row cap</Label>
				<Textarea id="sql-runner" bind:value={sqlText} rows={4} />
				<Button disabled={busy} onclick={() => void runSql()}>Run</Button>
				{#if queryResult}
					<p class="text-sm">
						{queryResult.access} · {queryResult.duration_ms} ms
						{#if queryResult.rows_affected !== null}· {queryResult.rows_affected} rows affected{/if}
						{#if queryResult.truncated}· more rows than shown{/if}
					</p>
					{#if queryResult.columns.length}
						<div class="overflow-auto">
							<table class="w-full text-sm">
								<thead><tr>{#each queryResult.columns as column}<th class="text-left">{column}</th>{/each}</tr></thead>
								<tbody>
									{#each queryResult.rows as row}
										<tr>{#each row as cell}<td>{cell ?? ""}</td>{/each}</tr>
									{/each}
								</tbody>
							</table>
						</div>
					{/if}
				{/if}
			</CardContent>
		</Card>
	{/if}
</div>
