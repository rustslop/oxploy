<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		Palette,
		Loader2,
		Save,
		RotateCcw,
		CheckCircle2,
		XCircle,
		X,
		Crown,
		Upload,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Separator } from "$lib/components/ui/separator";

	let isCloud = $derived(typeof window !== "undefined" && (window as any).__OXPLOY_CLOUD__ === true);

	interface WhitelabelSettings {
		appName: string;
		appDescription: string;
		logoUrl: string;
		faviconUrl: string;
		customCss: string;
		loginLogoUrl: string;
		supportUrl: string;
		docsUrl: string;
		errorPageTitle: string;
		errorPageDescription: string;
		metaTitle: string;
		footerText: string;
	}

	let appName = $state("Oxploy");
	let appDescription = $state("Docker deployment platform");
	let logoUrl = $state("");
	let faviconUrl = $state("");
	let loginLogoUrl = $state("");
	let customCss = $state("");
	let supportUrl = $state("");
	let docsUrl = $state("");
	let errorPageTitle = $state("Something went wrong");
	let errorPageDescription = $state("An unexpected error occurred.");
	let metaTitle = $state("Oxploy");
	let footerText = $state("");
	let toast: { ok: boolean; message: string } | null = $state(null);

	const DEFAULT_CSS_TEMPLATE = `/* ============================================
   Oxploy Default Theme - CSS Variables
   Modify these values to customize your instance.
   ============================================ */

:root {
  --background: 0 0% 100%;
  --foreground: 240 10% 3.9%;
  --primary: 240 5.9% 10%;
  --primary-foreground: 0 0% 98%;
  --secondary: 240 4.8% 95.9%;
  --secondary-foreground: 240 5.9% 10%;
  --muted: 240 4.8% 95.9%;
  --muted-foreground: 240 3.8% 46.1%;
  --accent: 240 4.8% 95.9%;
  --accent-foreground: 240 5.9% 10%;
  --destructive: 0 84.2% 50.2%;
  --border: 240 5.9% 90%;
  --radius: 0.5rem;
}

.dark {
  --background: 0 0% 0%;
  --foreground: 0 0% 98%;
  --primary: 0 0% 98%;
  --primary-foreground: 240 5.9% 10%;
  --secondary: 240 3.7% 15.9%;
  --secondary-foreground: 0 0% 98%;
  --muted: 240 3.7% 15.9%;
  --muted-foreground: 240 5% 64.9%;
  --accent: 240 3.7% 15.9%;
  --accent-foreground: 0 0% 98%;
  --destructive: 0 62.8% 30.6%;
  --border: 240 3.7% 15.9%;
}`;

	const settings = useQuery<WhitelabelSettings>(async () => {
		return {
			appName: "Oxploy",
			appDescription: "Docker deployment platform",
			logoUrl: "",
			faviconUrl: "",
			customCss: DEFAULT_CSS_TEMPLATE,
			loginLogoUrl: "",
			supportUrl: "",
			docsUrl: "",
			errorPageTitle: "Something went wrong",
			errorPageDescription: "An unexpected error occurred.",
			metaTitle: "Oxploy",
			footerText: "",
		};
	});

	$effect(() => {
		if (settings.data) {
			appName = settings.data.appName;
			appDescription = settings.data.appDescription;
			logoUrl = settings.data.logoUrl;
			faviconUrl = settings.data.faviconUrl;
			loginLogoUrl = settings.data.loginLogoUrl;
			customCss = settings.data.customCss || DEFAULT_CSS_TEMPLATE;
			supportUrl = settings.data.supportUrl;
			docsUrl = settings.data.docsUrl;
			errorPageTitle = settings.data.errorPageTitle;
			errorPageDescription = settings.data.errorPageDescription;
			metaTitle = settings.data.metaTitle;
			footerText = settings.data.footerText;
		}
	});

	const saveMut = useMutation(
		(data: WhitelabelSettings) => fetch("/api/v1/settings/whitelabeling", {
			method: "PUT",
			credentials: "include",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify(data),
		}).then(r => { if (!r.ok) throw new Error("Failed to save"); return r.json(); }),
		{
			onSuccess: () => {
				showToast(true, "Whitelabeling settings saved.");
			},
			onError: (err) => {
				showToast(false, `Failed to save: ${err}`);
			},
		},
	);

	function handleSave() {
		saveMut.mutate({
			appName,
			appDescription,
			logoUrl,
			faviconUrl,
			customCss,
			loginLogoUrl,
			supportUrl,
			docsUrl,
			errorPageTitle,
			errorPageDescription,
			metaTitle,
			footerText,
		});
	}

	function handleReset() {
		if (settings.data) {
			appName = settings.data.appName;
			appDescription = settings.data.appDescription;
			logoUrl = settings.data.logoUrl;
			faviconUrl = settings.data.faviconUrl;
			loginLogoUrl = settings.data.loginLogoUrl;
			customCss = settings.data.customCss || DEFAULT_CSS_TEMPLATE;
			supportUrl = settings.data.supportUrl;
			docsUrl = settings.data.docsUrl;
			errorPageTitle = settings.data.errorPageTitle;
			errorPageDescription = settings.data.errorPageDescription;
			metaTitle = settings.data.metaTitle;
			footerText = settings.data.footerText;
		}
	}

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}
</script>

{#if !isCloud}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex flex-col items-center justify-center gap-6 py-20 text-center">
					<div class="rounded-full bg-muted p-6">
						<Crown class="size-12 text-muted-foreground" />
					</div>
					<div>
						<h1 class="text-2xl font-semibold tracking-tight">Enterprise Feature</h1>
						<p class="text-sm text-muted-foreground mt-2 max-w-md">
							Whitelabeling is part of Oxploy Enterprise. Add a valid license to customize logos, colors, CSS, error pages, and more.
						</p>
					</div>
					<Button size="lg">
						<Crown class="mr-2 size-4" />
						Upgrade to Enterprise
					</Button>
				</div>
			</div>
		</Card>
	</div>
{:else}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
					<div>
						<h1 class="text-2xl font-semibold tracking-tight">Whitelabeling</h1>
						<p class="text-sm text-muted-foreground">Customize the look and feel of your Oxploy instance.</p>
					</div>
					<div class="flex items-center gap-2">
						<Button variant="outline" size="sm" onclick={handleReset} disabled={saveMut.isPending}>
							<RotateCcw class="size-3.5" />
							Reset
						</Button>
						<Button size="sm" onclick={handleSave} disabled={saveMut.isPending}>
							{#if saveMut.isPending}
								<Loader2 class="size-3.5 animate-spin" />
							{:else}
								<Save class="size-3.5" />
							{/if}
							Save
						</Button>
					</div>
				</div>

				{#if settings.isLoading}
					<div class="animate-pulse flex flex-col gap-4">
						{#each Array(5) as _}
							<div class="h-10 bg-muted rounded"></div>
						{/each}
					</div>
				{:else}
					<div class="flex flex-col gap-6 max-w-2xl">
						<!-- Branding -->
						<div class="flex flex-col gap-4">
							<h2 class="text-sm font-semibold">Branding</h2>
							<div class="flex flex-col gap-2">
								<Label>Application Name</Label>
								<Input placeholder="Oxploy" bind:value={appName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Application Description</Label>
								<Input placeholder="Docker deployment platform" bind:value={appDescription} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Meta Title</Label>
								<Input placeholder="Oxploy" bind:value={metaTitle} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Footer Text</Label>
								<Input placeholder="Powered by Oxploy" bind:value={footerText} />
							</div>
						</div>

						<Separator />

						<!-- Logos -->
						<div class="flex flex-col gap-4">
							<h2 class="text-sm font-semibold">Logos</h2>
							<div class="flex flex-col gap-2">
								<Label>Logo URL</Label>
								<Input placeholder="https://example.com/logo.svg" bind:value={logoUrl} />
								<p class="text-xs text-muted-foreground">URL to your logo image (SVG or PNG recommended).</p>
							</div>
							<div class="flex flex-col gap-2">
								<Label>Login Logo URL</Label>
								<Input placeholder="https://example.com/login-logo.svg" bind:value={loginLogoUrl} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Favicon URL</Label>
								<Input placeholder="https://example.com/favicon.ico" bind:value={faviconUrl} />
							</div>
						</div>

						<Separator />

						<!-- Links -->
						<div class="flex flex-col gap-4">
							<h2 class="text-sm font-semibold">Links</h2>
							<div class="flex flex-col gap-2">
								<Label>Support URL</Label>
								<Input placeholder="https://example.com/support" bind:value={supportUrl} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Documentation URL</Label>
								<Input placeholder="https://docs.example.com" bind:value={docsUrl} />
							</div>
						</div>

						<Separator />

						<!-- Error Page -->
						<div class="flex flex-col gap-4">
							<h2 class="text-sm font-semibold">Error Page</h2>
							<div class="flex flex-col gap-2">
								<Label>Error Page Title</Label>
								<Input placeholder="Something went wrong" bind:value={errorPageTitle} />
							</div>
							<div class="flex flex-col gap-2">
								<Label>Error Page Description</Label>
								<Input placeholder="An unexpected error occurred." bind:value={errorPageDescription} />
							</div>
						</div>

						<Separator />

						<!-- Custom CSS -->
						<div class="flex flex-col gap-4">
							<div class="flex items-center justify-between">
								<h2 class="text-sm font-semibold">Custom CSS</h2>
							</div>
							<Textarea
								class="font-mono text-xs min-h-[300px] resize-y"
								placeholder="/* Custom CSS */"
								bind:value={customCss}
							/>
							<p class="text-xs text-muted-foreground">
								Use CSS variables to customize the theme. Changes apply globally.
							</p>
						</div>
					</div>
				{/if}
			</div>
		</Card>
	</div>
{/if}

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
