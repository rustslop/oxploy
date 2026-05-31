<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/domains/dns-helper-modal.tsx

  DNS configuration guide dialog showing step-by-step instructions
  for setting up DNS records to point to the server.
  Visual parity: matches Dokploy's DnsHelperModal exactly — same Dialog
  structure, same Server icon in title, same rounded-lg border p-4 step cards,
  same bg-muted p-3 rounded-md record display, same Copy button, same
  AlertBlock info banner, same list-disc verification steps.

  Usage:
    <DnsHelperModal
      host="app.example.com"
      https={true}
      path="/"
      serverIp="203.0.113.50"
    >
      <Button variant="ghost" size="icon"><HelpCircle /></Button>
    </DnsHelperModal>
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import HelpCircle from "@lucide/svelte/icons/help-circle";
	import Server from "@lucide/svelte/icons/server";
	import Copy from "@lucide/svelte/icons/copy";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DnsHelperModalProps {
		/** Domain hostname */
		host: string;
		/** Whether HTTPS is enabled */
		https: boolean;
		/** URL path for the service */
		path?: string;
		/** Server IP address to configure DNS for */
		serverIp?: string;
		/** Trigger element — renders as the dialog trigger */
		children: Snippet;
	}

	let {
		host,
		https,
		path = "/",
		serverIp,
		children,
	}: DnsHelperModalProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let open = $state(false);

	// ── Derived ──────────────────────────────────────────────────────────

	let hostPrefix = $derived(host.split(".")[0]);

	// ── Handlers ─────────────────────────────────────────────────────────

	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text);
		toast.success("Copied to clipboard!");
	}
</script>

<!--
  Visual parity: matches Dokploy's DnsHelperModal exactly.
  Dialog with sm:max-w-2xl, DialogTitle with Server icon + "DNS Configuration Guide",
  AlertBlock type="info", step cards with rounded-lg border p-4,
  record display with bg-muted p-3 rounded-md.
-->
<Dialog bind:open>
	<DialogTrigger>
		{@render children()}
	</DialogTrigger>
	<DialogContent class="sm:max-w-2xl">
		<DialogHeader>
			<DialogTitle class="flex items-center gap-2">
				<Server class="size-5" />
				DNS Configuration Guide
			</DialogTitle>
			<DialogDescription>
				Follow these steps to configure your DNS records for {host}
			</DialogDescription>
		</DialogHeader>

		<div class="flex flex-col gap-4">
			<AlertBlock type="info">
				To make your domain accessible, you need to configure your DNS
				records with your domain provider (e.g., Cloudflare, GoDaddy,
				NameCheap).
			</AlertBlock>

			<div class="flex flex-col gap-6">
				<!-- Step 1: Add A Record -->
				<div class="rounded-lg border p-4">
					<h3 class="font-medium mb-2">1. Add A Record</h3>
					<div class="flex flex-col gap-3">
						<p class="text-sm text-muted-foreground">
							Create an A record that points your domain to the server's IP
							address:
						</p>
						<div class="flex flex-col gap-2">
							<div class="flex items-center justify-between gap-2 bg-muted p-3 rounded-md">
								<div>
									<p class="text-sm font-medium">Type: A</p>
									<p class="text-sm">
										Name: @ or {hostPrefix}
									</p>
									<p class="text-sm">
										Value: {serverIp || "Your server IP"}
									</p>
								</div>
								<Button
									variant="ghost"
									size="icon"
									onclick={() => copyToClipboard(serverIp || "")}
									disabled={!serverIp}
								>
									<Copy class="size-4" />
								</Button>
							</div>
						</div>
					</div>
				</div>

				<!-- Step 2: Verify Configuration -->
				<div class="rounded-lg border p-4">
					<h3 class="font-medium mb-2">2. Verify Configuration</h3>
					<div class="flex flex-col gap-3">
						<p class="text-sm text-muted-foreground">
							After configuring your DNS records:
						</p>
						<ul class="list-disc list-inside space-y-1 text-sm">
							<li>Wait for DNS propagation (usually 15-30 minutes)</li>
							<li>
								Test your domain by visiting:{" "}
								{https ? "https" : "http"}://{host}{path || "/"}
							</li>
							<li>Use a DNS lookup tool to verify your records</li>
						</ul>
					</div>
				</div>
			</div>
		</div>
	</DialogContent>
</Dialog>
