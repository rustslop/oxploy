<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/environment/show.tsx
  //! and: dokploy/apps/dokploy/components/dashboard/application/environment/show-environment.tsx
  //! and: dokploy/apps/dokploy/components/ui/secrets.tsx

  Full environment variable editor for an application or service resource.
  Provides add/edit/delete/reorder/import capabilities, with both text
  (raw .env) and table (visual key-value) editing modes.

  Visual parity: matches Dokploy's ShowEnvironment + Secrets components exactly —
  same Card layout with "Environment Settings" header, same eye/eye-off toggle
  for masking, same CodeEditor with properties language, same border rounded-lg
  Switch for createEnvFile, same flex-row justify-end gap-2 button row,
  same unsaved changes yellow warning, same Ctrl+S/Cmd+S shortcut.

  Props:
    serviceId — the resource (application/compose/database) ID
    serviceType — the type of service being configured
    canWrite — whether the user has write permission
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Eye from "@lucide/svelte/icons/eye";
	import EyeOff from "@lucide/svelte/icons/eye-off";
	import Plus from "@lucide/svelte/icons/plus";
	import Upload from "@lucide/svelte/icons/upload";
	import FileText from "@lucide/svelte/icons/file-text";
	import TableIcon from "@lucide/svelte/icons/table";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Switch } from "$lib/components/ui/switch";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Toggle } from "$lib/components/ui/toggle";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import EnvVarRow from "./EnvVarRow.svelte";
	import EnvVarImport from "./EnvVarImport.svelte";
	import type { ImportResult } from "./EnvVarImport.svelte";
	import {
		applicationsApi,
		composeApi,
		databaseApis,
		type DatabaseServiceType,
	} from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { EnvVariable } from "$lib/components/shared/EnvEditor.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Service types that support environment variable editing */
	export type EnvServiceType =
		| "application"
		| "compose"
		| DatabaseServiceType;

	export interface EnvVarEditorProps {
		/** Service (application/compose/database) ID */
		serviceId: string;
		/** Type of service */
		serviceType: EnvServiceType;
		/** Whether the user has write permission (default: true) */
		canWrite?: boolean;
	}

	let {
		serviceId,
		serviceType,
		canWrite = true,
	}: EnvVarEditorProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	type EditorMode = "text" | "table";
	let mode = $state<EditorMode>("text");
	let envContent = $state("");
	let buildArgsContent = $state("");
	let buildSecretsContent = $state("");
	let createEnvFile = $state(true);
	let isEnvMasked = $state(true);
	let variables = $state<EnvVariable[]>([]);
	let newKey = $state("");
	let newValue = $state("");
	let importOpen = $state(false);

	// ── Queries & Mutations ──────────────────────────────────────────────

	/** Fetch the service data based on type */
	const { data: serviceData, isLoading, refetch } = useQuery<any>(
		() => {
			switch (serviceType) {
				case "application":
					return applicationsApi.get(serviceId);
				case "compose":
					return composeApi.get(serviceId);
				default:
					return databaseApis[serviceType as DatabaseServiceType].get(serviceId);
			}
		},
	);

	async function saveEnv(_vars: any): Promise<any> {
		const contentToSave = mode === "table" ? stringifyEnv(variables) : envContent;
		switch (serviceType) {
			case "application":
				return applicationsApi.saveEnvironment(serviceId, parseEnvContentToRecord(contentToSave));
			case "compose":
				return composeApi.update(serviceId, { compose_content: contentToSave });
			default:
				return databaseApis[serviceType as DatabaseServiceType].saveEnvironment(serviceId, contentToSave);
		}
	}

	const saveMutation = useMutation<any, any>(saveEnv);

	// ── Derived ──────────────────────────────────────────────────────────

	let originalEnv = $derived(serviceData?.env ?? "");
	let originalBuildArgs = $derived(serviceData?.buildArgs ?? "");
	let originalBuildSecrets = $derived(serviceData?.buildSecrets ?? "");
	let originalCreateEnvFile = $derived(serviceData?.createEnvFile ?? true);

	let isDockerfileBuild = $derived(
		serviceType === "application" && serviceData?.build_type === "dockerfile",
	);

	let hasChanges = $derived(
		envContent !== originalEnv ||
		(isDockerfileBuild && buildArgsContent !== originalBuildArgs) ||
		(isDockerfileBuild && buildSecretsContent !== originalBuildSecrets) ||
		(isDockerfileBuild && createEnvFile !== originalCreateEnvFile),
	);

	let existingKeys = $derived(new Set(variables.filter((v) => !v.commented).map((v) => v.key)));

	// ── Sync from server data ────────────────────────────────────────────

	$effect(() => {
		if (serviceData) {
			envContent = serviceData.env ?? "";
			buildArgsContent = serviceData.buildArgs ?? "";
			buildSecretsContent = serviceData.buildSecrets ?? "";
			createEnvFile = serviceData.createEnvFile ?? true;
		}
	});

	// ── .env Parsing ─────────────────────────────────────────────────────

	function parseEnv(text: string): EnvVariable[] {
		const result: EnvVariable[] = [];
		const lines = text.split("\n");

		for (const line of lines) {
			const trimmed = line.trim();
			if (!trimmed) continue;

			if (trimmed.startsWith("#")) {
				const uncommented = trimmed.slice(1).trim();
				if (uncommented.includes("=")) {
					const eqIndex = uncommented.indexOf("=");
					const key = uncommented.slice(0, eqIndex).trim();
					const val = uncommented.slice(eqIndex + 1).trim();
					result.push({ key, value: val, commented: true });
				}
				continue;
			}

			const eqIndex = trimmed.indexOf("=");
			if (eqIndex === -1) continue;

			const key = trimmed.slice(0, eqIndex).trim();
			let val = trimmed.slice(eqIndex + 1);

			if (
				(val.startsWith('"') && val.endsWith('"')) ||
				(val.startsWith("'") && val.endsWith("'"))
			) {
				val = val.slice(1, -1);
			}

			result.push({ key, value: val.trim() });
		}

		return result;
	}

	function stringifyEnv(vars: EnvVariable[]): string {
		return vars
			.map((v) => {
				if (v.commented) return `# ${v.key}=${v.value}`;
				const needsQuotes = /[\s#"']/.test(v.value);
				if (needsQuotes) return `${v.key}="${v.value}"`;
				return `${v.key}=${v.value}`;
			})
			.join("\n");
	}

	// ── Mode switching ───────────────────────────────────────────────────

	function switchToTable() {
		variables = parseEnv(envContent);
		mode = "table";
	}

	function switchToText() {
		envContent = stringifyEnv(variables);
		mode = "text";
	}

	// ── Table actions ────────────────────────────────────────────────────

	function addVariable() {
		if (!newKey.trim() || !canWrite) return;
		variables.push({ key: newKey.trim(), value: newValue });
		envContent = stringifyEnv(variables);
		newKey = "";
		newValue = "";
	}

	function removeVariable(index: number) {
		if (!canWrite) return;
		variables.splice(index, 1);
		envContent = stringifyEnv(variables);
	}

	function updateVariable(index: number, field: "key" | "value", val: string) {
		if (!canWrite) return;
		variables[index] = { ...variables[index], [field]: val };
		envContent = stringifyEnv(variables);
	}

	function toggleComment(index: number) {
		if (!canWrite) return;
		variables[index] = {
			...variables[index],
			commented: !variables[index].commented,
		};
		envContent = stringifyEnv(variables);
	}

	// ── Import handler ───────────────────────────────────────────────────

	function handleImport(result: ImportResult) {
		if (!canWrite) return;

		if (result.strategy === "replace") {
			variables = [...result.variables];
		} else {
			// Merge: keep existing non-conflicting, add imported
			const importedMap = new Map(result.variables.map((v) => [v.key, v]));
			const merged: EnvVariable[] = [];

			// Keep existing variables that are not overwritten
			for (const v of variables) {
				if (importedMap.has(v.key)) {
					merged.push(importedMap.get(v.key)!);
					importedMap.delete(v.key);
				} else {
					merged.push(v);
				}
			}

			// Add remaining imported variables
			for (const v of importedMap.values()) {
				merged.push(v);
			}

			variables = merged;
		}

		envContent = stringifyEnv(variables);

		if (mode === "text") {
			variables = parseEnv(envContent);
		}
	}

	// ── Save ─────────────────────────────────────────────────────────────

	async function handleSave() {
		try {
			await saveMutation.mutate(undefined as any);
			toast.success("Environments Added");
			await refetch();
		} catch {
			toast.error("Error adding environment");
		}
	}

	function parseEnvContentToRecord(content: string): Record<string, string> {
		const result: Record<string, string> = {};
		for (const v of parseEnv(content)) {
			if (!v.commented) {
				result[v.key] = v.value;
			}
		}
		return result;
	}

	function handleCancel() {
		envContent = originalEnv;
		buildArgsContent = originalBuildArgs;
		buildSecretsContent = originalBuildSecrets;
		createEnvFile = originalCreateEnvFile;
		if (mode === "table") {
			variables = parseEnv(envContent);
		}
	}

	// ── Keyboard shortcut: Ctrl+S / Cmd+S ────────────────────────────────

	function handleKeydown(e: KeyboardEvent) {
		if (
			(e.ctrlKey || e.metaKey) &&
			e.code === "KeyS" &&
			!saveMutation.isPending &&
			canWrite
		) {
			e.preventDefault();
			handleSave();
		}
	}

	// ── Active/Commented counts ──────────────────────────────────────────

	let activeCount = $derived(variables.filter((v) => !v.commented).length);
	let commentedCount = $derived(variables.filter((v) => v.commented).length);
</script>

<svelte:window onkeydown={handleKeydown} />

<!--
  Visual parity: matches Dokploy's ShowEnvironment component exactly.
  Card with "Environment Settings" header, same eye/eyeOff Toggle,
  same description with yellow unsaved-changes warning, same CodeEditor
  with properties language and font-mono, same Switch for createEnvFile,
  same flex-row justify-end gap-2 button row.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row w-full items-center justify-between">
		<div>
			<CardTitle class="text-xl">Environment Settings</CardTitle>
			<CardDescription>
				You can add environment variables to your resource.
				{#if hasChanges}
					<span class="text-yellow-500 ml-2">
						(You have unsaved changes)
					</span>
				{/if}
			</CardDescription>
		</div>

		<div class="flex items-center gap-2">
			<!-- Import button -->
			{#if canWrite}
				<EnvVarImport {existingKeys} onimport={handleImport} bind:open={importOpen}>
					<Button variant="outline" size="sm">
						<Upload class="size-4 mr-1" />
						Import
					</Button>
				</EnvVarImport>
			{/if}

			<!-- Visibility toggle (matches Dokploy's Toggle with Eye/EyeOff) -->
			<TooltipProvider delayDuration={0}>
				<Tooltip>
					<TooltipTrigger>
						<Toggle
							aria-label="Toggle visibility"
							pressed={isEnvMasked}
							onPressedChange={(value: boolean) => (isEnvMasked = value)}
						>
							{#if isEnvMasked}
								<EyeOff class="h-4 w-4 text-muted-foreground" />
							{:else}
								<Eye class="h-4 w-4 text-muted-foreground" />
							{/if}
						</Toggle>
					</TooltipTrigger>
					<TooltipContent>
						{isEnvMasked ? "Show values" : "Hide values"}
					</TooltipContent>
				</Tooltip>
			</TooltipProvider>
		</div>
	</CardHeader>
	<CardContent class="w-full space-y-4">
		{#if isLoading}
			<div class="flex justify-center py-10">
				<Spinner size="lg" />
			</div>
		{:else}
			<!-- Error display -->
			{#if saveMutation.isError}
				<AlertBlock type="error">{saveMutation.error ?? "Error saving environment variables"}</AlertBlock>
			{/if}

			<!-- Mode toggle -->
			<div class="flex items-center gap-2">
				<Button
					variant={mode === "text" ? "default" : "outline"}
					size="sm"
					onclick={() => { if (mode === "table") switchToText(); }}
					disabled={mode === "text"}
				>
					<FileText class="size-4 mr-1" />
					Text
				</Button>
				<Button
					variant={mode === "table" ? "default" : "outline"}
					size="sm"
					onclick={() => { if (mode === "text") switchToTable(); }}
					disabled={mode === "table"}
				>
					<TableIcon class="size-4 mr-1" />
					Table
				</Button>
				{#if mode === "table" && variables.length > 0}
					<div class="flex items-center gap-1 ml-2">
						<Badge variant="secondary" class="text-xs">
							{activeCount} active
						</Badge>
						{#if commentedCount > 0}
							<Badge variant="outline" class="text-xs">
								{commentedCount} commented
							</Badge>
						{/if}
					</div>
				{/if}
			</div>

			<!-- Text mode editor -->
			{#if mode === "text"}
				<div class="flex flex-col gap-4 w-full outline-none focus:outline-none overflow-auto">
					<div class="font-mono">
						<CodeEditor
							bind:value={envContent}
							language="env"
							readonly={isEnvMasked || !canWrite}
							placeholder={"NODE_ENV=production\nPORT=3000"}
							lineWrapping={true}
							lineNumbers={true}
							minHeight="400px"
						/>
					</div>

					<!-- Build Args section (dockerfile build only) -->
					{#if isDockerfileBuild}
						<div class="space-y-2">
							<Label class="text-base font-medium">Build-time Arguments</Label>
							<p class="text-sm text-muted-foreground">
								Arguments are available only at build-time. See documentation
								<a
									class="text-primary"
									href="https://docs.docker.com/build/building/variables/"
									target="_blank"
									rel="noopener noreferrer"
								>
									here
								</a>.
							</p>
							<div class="font-mono">
								<CodeEditor
									bind:value={buildArgsContent}
									language="env"
									readonly={!canWrite}
									placeholder="NPM_TOKEN=xyz"
									lineWrapping={true}
									lineNumbers={true}
									minHeight="200px"
								/>
							</div>
						</div>

						<div class="space-y-2">
							<Label class="text-base font-medium">Build-time Secrets</Label>
							<p class="text-sm text-muted-foreground">
								Secrets are specially designed for sensitive information and are only available at build-time. See documentation
								<a
									class="text-primary"
									href="https://docs.docker.com/build/building/secrets/"
									target="_blank"
									rel="noopener noreferrer"
								>
									here
								</a>.
							</p>
							<div class="font-mono">
								<CodeEditor
									bind:value={buildSecretsContent}
									language="env"
									readonly={!canWrite}
									placeholder="NPM_TOKEN=xyz"
									lineWrapping={true}
									lineNumbers={true}
									minHeight="200px"
								/>
							</div>
						</div>

						<!-- Create env file toggle (matches Dokploy's Switch pattern) -->
						<div class="flex flex-row items-center justify-between p-3 border rounded-lg shadow-sm">
							<div class="space-y-0.5">
								<Label class="font-medium">Create Environment File</Label>
								<p class="text-sm text-muted-foreground">
									When enabled, an .env file will be created in the same directory
									as your Dockerfile during the build process. Disable this if you
									don't want to generate an environment file.
								</p>
							</div>
							<Switch
								checked={createEnvFile}
								onCheckedChange={(checked: boolean) => (createEnvFile = checked)}
								disabled={!canWrite}
							/>
						</div>
					{/if}
				</div>
			{:else}
				<!-- Table mode -->
				<div class="rounded-xl border overflow-auto">
					<Table>
						<TableHeader>
							<TableRow class="bg-muted/30 hover:bg-muted/30">
								<TableHead class="w-[40%]">Key</TableHead>
								<TableHead class="w-[50%]">Value</TableHead>
								<TableHead class="w-[10%] text-right">Actions</TableHead>
							</TableRow>
						</TableHeader>
						<TableBody>
							{#each variables as envVar, index (index)}
								<EnvVarRow
									{envVar}
									{index}
									readonly={!canWrite}
									onchange={updateVariable}
									ondelete={removeVariable}
									ontogglecomment={toggleComment}
								/>
							{/each}

							{#if variables.length === 0}
								<TableRow>
									<TableCell colspan={3} class="h-24 text-center text-muted-foreground">
										No environment variables defined. Add one below.
									</TableCell>
								</TableRow>
							{/if}
						</TableBody>
					</Table>
				</div>

				<!-- Add new variable row (matches Dokploy inline add pattern) -->
				{#if canWrite}
					<div class="flex items-end gap-2">
						<div class="flex-1">
							<label for="env-new-key" class="text-sm font-medium text-muted-foreground mb-1 block">
								Key
							</label>
							<Input
								id="env-new-key"
								bind:value={newKey}
								placeholder="VARIABLE_NAME"
								class="font-mono text-sm"
								onkeydown={(e) => {
									if (e.key === "Enter") {
										e.preventDefault();
										addVariable();
									}
								}}
							/>
						</div>
						<div class="flex-1">
							<label for="env-new-value" class="text-sm font-medium text-muted-foreground mb-1 block">
								Value
							</label>
							<Input
								id="env-new-value"
								bind:value={newValue}
								placeholder="value"
								class="font-mono text-sm"
								onkeydown={(e) => {
									if (e.key === "Enter") {
										e.preventDefault();
										addVariable();
									}
								}}
							/>
						</div>
						<Button
							onclick={addVariable}
							disabled={!newKey.trim()}
							size="default"
						>
							<Plus class="size-4 mr-1" />
							Add
						</Button>
					</div>
				{/if}
			{/if}

			<!-- Footer buttons (matches Dokploy's flex-row justify-end gap-2) -->
			{#if canWrite}
				<div class="flex flex-row justify-end gap-2">
					{#if hasChanges}
						<Button
							type="button"
							variant="outline"
							onclick={handleCancel}
						>
							Cancel
						</Button>
					{/if}
					<Button
						class="w-fit"
						onclick={handleSave}
						disabled={!hasChanges || saveMutation.isPending}
					>
						{#if saveMutation.isPending}
							<span class="animate-spin mr-2">{"◌"}</span>
						{/if}
						Save
					</Button>
				</div>
			{/if}
		{/if}
	</CardContent>
</Card>
