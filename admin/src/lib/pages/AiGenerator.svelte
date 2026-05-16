<script lang="ts">
	import { Bot, Loader2, AlertCircle, Sparkles, Copy, Check } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import CodeEditor from "$lib/components/CodeEditor.svelte";

	let description = $state("");
	let suggestion = $state("");
	let isLoading = $state(false);
	let error = $state<string | null>(null);
	let copied = $state(false);

	async function generate() {
		if (!description.trim()) return;

		isLoading = true;
		error = null;
		suggestion = "";

		try {
			const res = await fetch("/api/v1/ai/suggest", {
				method: "POST",
				credentials: "include",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify({ description: description.trim() }),
			});

			if (!res.ok) {
				const body = await res.json().catch(() => ({}));
				throw new Error((body as Record<string, string>).detail || res.statusText);
			}

			const data = await res.json() as { suggestion: string };
			suggestion = data.suggestion ?? "";
		} catch (e) {
			error = e instanceof Error ? e.message : "Failed to generate suggestion";
		} finally {
			isLoading = false;
		}
	}

	async function copySuggestion() {
		if (!suggestion) return;
		try {
			await navigator.clipboard.writeText(suggestion);
			copied = true;
			setTimeout(() => { copied = false; }, 2000);
		} catch {
			// Fallback: select text
		}
	}

	function handleKeydown(e: KeyboardEvent) {
		if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
			generate();
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<!-- Header -->
			<div class="flex items-center gap-3">
				<Sparkles class="size-5 text-muted-foreground" />
				<h1 class="text-3xl font-semibold tracking-tight">AI Template Generator</h1>
			</div>

			<p class="text-sm text-muted-foreground -mt-3">
				Describe the application you want to deploy and the AI will generate a Docker Compose configuration.
			</p>

			<!-- Input area -->
			<div class="flex flex-col gap-3">
				<label for="ai-description" class="text-sm font-medium">
					Application Description
				</label>
				<textarea
					id="ai-description"
					bind:value={description}
					placeholder="e.g., A Next.js web application with a PostgreSQL database and Redis cache, using S3 for file uploads..."
					class="w-full min-h-[140px] rounded-lg border border-input bg-background px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring resize-y"
					disabled={isLoading}
					onkeydown={handleKeydown}
				></textarea>
				<div class="flex items-center justify-between">
					<span class="text-xs text-muted-foreground">
						Press {navigator.platform?.includes("Mac") ? "Cmd" : "Ctrl"}+Enter to generate
					</span>
					<Button
						onclick={generate}
						disabled={isLoading || !description.trim()}
						size="sm"
					>
						{#if isLoading}
							<Loader2 class="size-4 animate-spin" />
							Generating...
						{:else}
							<Bot class="size-4" />
							Generate
						{/if}
					</Button>
				</div>
			</div>

			<!-- Error -->
			{#if error}
				<div class="flex items-start gap-3 rounded-lg border border-red-200 bg-red-50 dark:border-red-800 dark:bg-red-950 p-4">
					<AlertCircle class="size-5 text-red-500 shrink-0 mt-0.5" />
					<div>
						<p class="text-sm font-medium text-red-700 dark:text-red-300">Generation failed</p>
						<p class="text-xs text-red-600 dark:text-red-400 mt-1">{error}</p>
					</div>
				</div>
			{/if}

			<!-- Result -->
			{#if suggestion}
				<div class="flex flex-col gap-2 flex-1">
					<div class="flex items-center justify-between">
						<span class="text-sm font-medium">Generated Configuration</span>
						<Button variant="ghost" size="sm" onclick={copySuggestion}>
							{#if copied}
								<Check class="size-4 text-emerald-500" />
								Copied!
							{:else}
								<Copy class="size-4" />
								Copy
							{/if}
						</Button>
					</div>
					<div class="h-[300px]">
						<CodeEditor
							bind:value={suggestion}
							language="yaml"
							readonly={true}
						/>
					</div>
				</div>
			{:else if !isLoading && !error}
				<div class="flex-1 flex items-center justify-center">
					<div class="text-center text-muted-foreground">
						<Bot class="size-12 mx-auto mb-3 opacity-20" />
						<p class="text-sm">Your generated configuration will appear here</p>
					</div>
				</div>
			{/if}
		</div>
	</Card>
</div>
