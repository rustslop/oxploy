<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/show.tsx

  General settings card for a Compose service. Shows Deploy Settings card
  with ComposeActions, followed by provider source configuration.

  Visual parity: matches Dokploy's ShowGeneralCompose component exactly —
  same Card layout with Badge for compose type, same CardDescription,
  same ComposeActions placement inside CardContent.
-->
<script lang="ts">
	import { Badge } from "$lib/components/ui/badge";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import ComposeActions from "./ComposeActions.svelte";
	import { useCompose } from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeGeneralProps {
		/** Compose service ID */
		composeId: string;
		/** Whether user has deployment permission */
		canDeploy?: boolean;
		/** Whether user has service update permission */
		canUpdateService?: boolean;
	}

	let {
		composeId,
		canDeploy = true,
		canUpdateService = true,
	}: ComposeGeneralProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data } = useCompose(composeId);

	// ── Derived ──────────────────────────────────────────────────────────

	let composeTypeLabel = $derived(
		data?.compose_type === "docker-compose" ? "Compose" : "Stack",
	);
</script>

<!--
  Visual parity: matches Dokploy's ShowGeneralCompose exactly.
  Card bg-background with CardHeader containing flex-row between title+badge.
  CardContent flex flex-col gap-4 with ComposeActions.
-->
<Card class="bg-background">
	<CardHeader>
		<div class="flex flex-row gap-2 justify-between flex-wrap">
			<CardTitle class="text-xl">Deploy Settings</CardTitle>
			<Badge>{composeTypeLabel}</Badge>
		</div>
		<CardDescription>
			Create a compose file to deploy your compose
		</CardDescription>
	</CardHeader>
	<CardContent class="flex flex-col gap-4 flex-wrap">
		<ComposeActions {composeId} {canDeploy} {canUpdateService} />
	</CardContent>
</Card>
