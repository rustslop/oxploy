<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/advanced/ports/show-port.tsx
  //!          dokploy/apps/dokploy/components/dashboard/application/advanced/ports/handle-ports.tsx

  Port configuration panel — top-level container for managing application port mappings.
  Visual parity: matches Dokploy's port section exactly. This is the main entry point
  that renders PortList (which contains PortForm for add/edit, and delete via ConfirmDialog).

  The component simply delegates to PortList, which contains the full Card layout,
  empty state, port cards, and inline add/edit/delete actions — matching Dokploy's
  ShowPorts component structure exactly.

  Props:
    applicationId — the application to manage ports for
-->
<script lang="ts">
	import PortList from "./PortList.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface PortMappingProps {
		/** Application ID whose ports to manage */
		applicationId: string;
	}

	let { applicationId }: PortMappingProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's port section exactly.
  PortList renders the full Card with header, empty state, and populated state.
-->
<PortList {applicationId} />
