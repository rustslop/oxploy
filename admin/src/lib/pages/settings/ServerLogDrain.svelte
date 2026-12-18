<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Box, Layers, RotateCw, ScrollText, Trash2 } from "lucide-svelte";
	import {
		LOG_DRAIN_KINDS,
		logDrainApi,
		type LogDrainKind,
		type LogDrainStatus,
	} from "$lib/api/client";
	import NumberTile from "$lib/components/shared/NumberTile.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";

	// The log drain of one server. The page mounts it again for each server, so nothing read for
	// another server is shown here.
	let { serverId, serverName }: { serverId: string; serverName: string } = $props();

	const drain = useQuery(() => logDrainApi.status(serverId));

	// ── The form ─────────────────────────────────────────────────────────

	/** One setting of a drain, by the name the API refuses it under: the kind, a dot, the field. */
	type DrainSetting =
		| "axiom.api_key"
		| "axiom.dataset"
		| "axiom.domain"
		| "new_relic.license_key"
		| "new_relic.base_uri"
		| "cloudwatch.access_key_id"
		| "cloudwatch.secret_access_key"
		| "cloudwatch.region"
		| "cloudwatch.group"
		| "cloudwatch.stream_prefix"
		| "cloudwatch.endpoint"
		| "custom.config"
		| "custom.parsers";

	type DrainValues = { kind: LogDrainKind } & Record<DrainSetting, string>;

	const DRAIN_FIELDS: Record<
		DrainSetting,
		{
			drain: Exclude<LogDrainKind, "none">;
			label: string;
			/** The setting holds a key: an answer only says whether there is one. */
			key?: boolean;
			/** The setting has to be given where no key of it is saved. */
			needed?: boolean;
			code?: boolean;
			placeholder?: string;
			help?: string;
		}
	> = {
		"axiom.api_key": { drain: "axiom", label: "API token", key: true, needed: true, help: "With write access to the dataset." },
		"axiom.dataset": { drain: "axiom", label: "Dataset", needed: true },
		"axiom.domain": {
			drain: "axiom",
			label: "Domain",
			help: "api.axiom.co when left empty; another for a self-hosted Axiom.",
		},
		"new_relic.license_key": { drain: "new_relic", label: "License key", key: true, needed: true },
		"new_relic.base_uri": {
			drain: "new_relic",
			label: "Logs API",
			help: "https://log-api.newrelic.com/log/v1 when left empty, and https://log-api.eu.newrelic.com/log/v1 for an account in the EU.",
		},
		"cloudwatch.access_key_id": {
			drain: "cloudwatch",
			label: "Access key ID",
			key: true,
			needed: true,
			help: "Of an IAM user allowed to write the log group.",
		},
		"cloudwatch.secret_access_key": {
			drain: "cloudwatch",
			label: "Secret access key",
			key: true,
			needed: true,
		},
		"cloudwatch.region": { drain: "cloudwatch", label: "Region", needed: true, placeholder: "us-east-1" },
		"cloudwatch.group": { drain: "cloudwatch", label: "Log group", needed: true, help: "Made where it is not." },
		"cloudwatch.stream_prefix": {
			drain: "cloudwatch",
			label: "Stream prefix",
			help: "The tag of the container follows it; oxploy- when left empty.",
		},
		"cloudwatch.endpoint": {
			drain: "cloudwatch",
			label: "Endpoint",
			help: "Another one for the CloudWatch Logs API, for a private partition or a stand-in.",
		},
		"custom.config": {
			drain: "custom",
			label: "Fluent Bit configuration",
			needed: true,
			code: true,
			help: "The classic sections, with its plugins named literally. lua, wasm, exec, exec_wasi and file are refused.",
		},
		"custom.parsers": {
			drain: "custom",
			label: "Parsers file",
			code: true,
			help: "Parser sections only, for the Parsers_File the configuration names.",
		},
	};

	const KEPT_KEY = "A key is saved. Leave this empty to keep it.";

	function fieldOf(setting: DrainSetting): string {
		return setting.slice(setting.indexOf(".") + 1);
	}

	const empty: DrainValues = {
		kind: "none",
		...(Object.fromEntries(Object.keys(DRAIN_FIELDS).map((setting) => [setting, ""])) as Record<
			DrainSetting,
			string
		>),
	};
	let values = $state<DrainValues>({ ...empty });

	/** The settings of the saved drain, under the key of its kind. */
	function partOf(status: LogDrainStatus): Record<string, string | boolean | null | undefined> {
		const settings = status.settings;
		const part =
			status.kind === "axiom" ? settings?.axiom :
			status.kind === "new_relic" ? settings?.newrelic :
			status.kind === "cloudwatch" ? settings?.cloudwatch :
			status.kind === "custom" ? settings?.custom :
			undefined;
		return part ? Object.fromEntries(Object.entries(part)) : {};
	}

	/** The form shows what is saved: a key as an empty field, since an answer never sends one back. */
	function read(status: LogDrainStatus): DrainValues {
		const part = partOf(status);
		return {
			...empty,
			kind: status.kind,
			...(Object.fromEntries(
				(Object.keys(DRAIN_FIELDS) as DrainSetting[]).map((setting) => {
					const saved = part[fieldOf(setting)];
					return [setting, typeof saved === "string" ? saved : ""];
				}),
			) as Record<DrainSetting, string>),
		};
	}

	$effect(() => {
		if (drain.data) values = read(drain.data);
	});

	/** The keys that are saved, so that their fields need nothing typed. */
	const savedKeys = $derived.by(() => {
		const status = drain.data;
		if (!status) return new Set<DrainSetting>();
		const part = partOf(status);
		return new Set(
			(Object.keys(DRAIN_FIELDS) as DrainSetting[]).filter(
				(setting) => DRAIN_FIELDS[setting].key && part[fieldOf(setting)] === true,
			),
		);
	});

	const fields = $derived.by(() => {
		const list: Field<DrainValues>[] = [
			{ kind: "select", name: "kind", label: "Drain", options: LOG_DRAIN_KINDS },
		];
		if (values.kind === "none") return list;
		for (const [setting, field] of Object.entries(DRAIN_FIELDS) as [DrainSetting, (typeof DRAIN_FIELDS)[DrainSetting]][]) {
			if (field.drain !== values.kind) continue;
			const kept = field.key === true && savedKeys.has(setting);
			const typed: Field<DrainValues> = {
				kind: "text",
				name: setting,
				label: field.label,
				required: field.needed === true && !kept,
				placeholder: field.placeholder,
				help: kept ? KEPT_KEY : field.help,
			};
			list.push(field.code ? { ...typed, kind: "code" } : field.key ? { ...typed, kind: "secret" } : typed);
		}
		return list;
	});

	/** The settings of the kind picked, as the request spells them: a field left empty is left out, and a key left out keeps the one saved. */
	function bodyOf(typed: DrainValues): Parameters<typeof logDrainApi.save>[1] {
		const value = (setting: DrainSetting) => typed[setting].trim();
		const maybe = (setting: DrainSetting) => {
			const text = value(setting);
			return text === "" ? undefined : text;
		};
		switch (typed.kind) {
			case "none":
				return { kind: "none" };
			case "axiom": {
				const api_key = maybe("axiom.api_key");
				const domain = maybe("axiom.domain");
				return {
					kind: "axiom",
					axiom: {
						dataset: value("axiom.dataset"),
						...(api_key !== undefined ? { api_key } : {}),
						...(domain !== undefined ? { domain } : {}),
					},
				};
			}
			case "new_relic": {
				const license_key = maybe("new_relic.license_key");
				const base_uri = maybe("new_relic.base_uri");
				return {
					kind: "new_relic",
					newrelic: {
						...(license_key !== undefined ? { license_key } : {}),
						...(base_uri !== undefined ? { base_uri } : {}),
					},
				};
			}
			case "cloudwatch": {
				const access_key_id = maybe("cloudwatch.access_key_id");
				const secret_access_key = maybe("cloudwatch.secret_access_key");
				const endpoint = maybe("cloudwatch.endpoint");
				const stream_prefix = maybe("cloudwatch.stream_prefix");
				return {
					kind: "cloudwatch",
					cloudwatch: {
						region: value("cloudwatch.region"),
						group: value("cloudwatch.group"),
						...(access_key_id !== undefined ? { access_key_id } : {}),
						...(secret_access_key !== undefined ? { secret_access_key } : {}),
						...(stream_prefix !== undefined ? { stream_prefix } : {}),
						...(endpoint !== undefined ? { endpoint } : {}),
					},
				};
			}
			case "custom": {
				const parsers = maybe("custom.parsers");
				return {
					kind: "custom",
					custom: {
						config: value("custom.config"),
						...(parsers !== undefined ? { parsers } : {}),
					},
				};
			}
		}
	}

	let answer = $state<LogDrainStatus | null>(null);
	const save = useMutation((typed: DrainValues) => logDrainApi.save(serverId, bodyOf(typed)), {
		onSuccess: (stored) => {
			answer = stored;
			void drain.refetch();
		},
	});

	// ── What is saved, and how the container is ──────────────────────────

	type SavedRow = { id: string; setting: string; value: string };

	const savedColumns: Column<SavedRow>[] = [
		{ label: "Setting", value: (row) => row.setting, class: "font-medium" },
		{ label: "Value", value: (row) => row.value, class: "whitespace-pre-wrap font-mono text-xs" },
	];

	const savedRows = $derived.by(() => {
		const status = drain.data;
		if (!status?.settings) return [];
		return Object.entries(partOf(status)).map(([field, value]) => {
			const setting = `${status.kind}.${field}` as DrainSetting;
			return {
				id: field,
				setting: DRAIN_FIELDS[setting]?.label ?? field,
				value: typeof value === "boolean" ? (value ? "Saved" : "Not set") : value ?? "",
			};
		});
	});

	const kindLabel = $derived(LOG_DRAIN_KINDS.find((option) => option.value === drain.data?.kind)?.label ?? "—");
	const containerState = $derived.by(() => {
		const container = drain.data?.container;
		if (!container) return drain.data?.warning ? "Not read" : "None";
		return container.running ? "Running" : "Not running";
	});
	const warning = $derived(answer?.warning ?? drain.data?.warning ?? null);

	// ── The removal ──────────────────────────────────────────────────────

	let confirmRemove = $state(false);
	const remove = useMutation((_v: void) => logDrainApi.remove(serverId), {
		onSuccess: (stored) => {
			answer = stored;
			confirmRemove = false;
			void drain.refetch();
		},
	});
</script>

{#if drain.error}
	<div role="alert" class="flex flex-col items-center justify-center gap-3 py-8 text-center">
		<p class="text-sm text-destructive">{drain.error}</p>
		<Button variant="outline" onclick={() => drain.refetch()}>Retry</Button>
	</div>
{:else}
	<div class="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
		<NumberTile icon={Layers} label="Drain" value={drain.data ? kindLabel : null} />
		<NumberTile
			icon={Box}
			label="Container"
			value={drain.data ? containerState : null}
			detail={drain.data?.container?.status ?? null}
		/>
		<NumberTile icon={RotateCw} label="Restarts" value={drain.data?.container?.restart_count ?? null} />
		<NumberTile
			icon={ScrollText}
			label="Exit code"
			value={drain.data?.container?.exit_code ?? null}
		/>
	</div>

	{#if answer?.message}
		<p role="status" class="text-sm text-muted-foreground">{answer.message}</p>
	{/if}
	{#if warning}
		<p role="alert" class="text-sm text-destructive">{warning}</p>
	{/if}

	<ResourceTable
		columns={savedColumns}
		rows={drain.data ? savedRows : null}
		loading={drain.isLoading}
		emptyText="No log drain is saved for this server."
	/>

	<p class="text-sm text-muted-foreground">
		A service of a compose file sends what it writes to the drain when it carries the label
		<span class="font-mono text-xs">{drain.data?.resource_label ?? "com.oxploy.log-drain"}</span>
		set to <span class="font-mono text-xs">true</span>, from its next deploy. An application or a database cannot opt in.
	</p>

	<div class="max-w-xl border rounded-lg p-4">
		<ResourceForm
			{fields}
			bind:values={values}
			title="Log drain of {serverName}"
			description="A Fluent Bit container that Oxploy runs on the server. The keys are encrypted at rest and never shown again."
			submitLabel={values.kind === "none" ? "Save: send nothing" : "Save and run the drain"}
			pending={save.isPending}
			error={save.error}
			fieldErrors={save.fields}
			onsubmit={(typed) => save.mutate(typed)}
		/>
	</div>

	{#if drain.data && (drain.data.kind !== "none" || drain.data.container)}
		<Button
			variant="outline"
			size="sm"
			class="text-destructive hover:text-destructive"
			onclick={() => (confirmRemove = true)}
		>
			<Trash2 class="size-4" />
			Remove the drain
		</Button>
	{/if}
{/if}

<Dialog open={confirmRemove} onOpenChange={(open) => { if (!open) confirmRemove = false; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Remove the log drain</DialogTitle>
			<DialogDescription>
				The drain is removed from {serverName}, and its settings are forgotten, with their keys. Docker does not hold back a container that still sends to the drain's address.
			</DialogDescription>
		</DialogHeader>
		{#if remove.error}
			<p role="alert" class="text-sm text-destructive">{remove.error}</p>
		{/if}
		<DialogFooter>
			<DialogClose>
				<Button variant="outline" disabled={remove.isPending}>Cancel</Button>
			</DialogClose>
			<Button variant="destructive" disabled={remove.isPending} onclick={() => remove.mutate()}>
				{remove.isPending ? "Removing…" : "Remove"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
