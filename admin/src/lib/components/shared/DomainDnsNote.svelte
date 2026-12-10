<script lang="ts">
	import { domainsApi, type Domain } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import { ExternalLink } from "lucide-svelte";

	// What the API answered about the DNS of a domain it just stored: the pre-check of the host
	// before the proxy asks for a certificate (DOM-008), and what became of its record at a DNS
	// provider whose zone covers it (DNS-004).
	let { domain }: { domain: Domain | null } = $props();

	const lines = $derived.by(() => {
		if (!domain) return [];
		const found: { warning: boolean; text: string }[] = [];
		if (domain.dns_check) {
			found.push({ warning: Boolean(domain.dns_check.warning), text: `DNS check: ${domain.dns_check.message}` });
		} else if (domain.https) {
			found.push({
				warning: false,
				text: "No certificate is asked for this domain, so its DNS was not checked.",
			});
		}
		if (domain.managed_dns) {
			const failed = domain.managed_dns.status === "failed" || domain.managed_dns.status === "conflict";
			found.push({ warning: failed, text: `DNS record: ${domain.managed_dns.message}` });
		} else {
			found.push({
				warning: false,
				text: `No DNS provider has a zone that covers ${domain.host}, so its record is left to you.`,
			});
		}
		return found;
	});

	// Where the record is not Oxploy's to make, Domain Connect (DNS-007) sends the user to the
	// DNS provider, which shows the record and asks to apply it.
	let connectMessage = $state<string | null>(null);
	async function connect() {
		if (!domain) return;
		connectMessage = null;
		try {
			const answer = await domainsApi.domainConnect(domain.id);
			if (answer.url) window.open(answer.url, "_blank", "noopener");
			else connectMessage = answer.message ?? "The DNS provider cannot be asked to make this record.";
		} catch (error) {
			connectMessage = error instanceof Error ? error.message : String(error);
		}
	}
</script>

{#if lines.length > 0}
	<div class="flex flex-col gap-2 rounded-md border p-3 text-sm">
		<ul class="flex flex-col gap-1">
			{#each lines as line}
				<li class={line.warning ? "text-amber-600 dark:text-amber-400" : "text-muted-foreground"}>{line.text}</li>
			{/each}
		</ul>
		{#if domain && (!domain.managed_dns || domain.managed_dns.status === "failed")}
			<Button variant="outline" size="sm" class="w-fit" onclick={connect}>
				<ExternalLink class="size-3.5" />
				Create the record at the DNS provider
			</Button>
		{/if}
		{#if connectMessage}
			<p class="text-destructive">{connectMessage}</p>
		{/if}
	</div>
{/if}
