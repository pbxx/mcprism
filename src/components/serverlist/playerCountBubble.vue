<script setup lang="ts">
import type { ServerInfo } from '../../../shared/desktop'

defineProps<{ info?: ServerInfo }>()
</script>

<template>
    <div v-if="info?.online" class="playerCountBubble online"><span>{{info.players}}</span> <i class="bi bi-circle-fill"></i></div>
    <div v-else-if="!info" class="playerCountBubble loading"><span>...</span></div>
    <div v-else class="playerCountBubble offline"><span>offline</span> <i class="bi bi-circle-fill"></i></div>
</template>

<style>
    .playerCountBubble {
        position: absolute;
        right: -6px;
        top: -6px;

        display: flex;
        flex-direction: row-reverse;
        align-items: center;

        background-color: #121212;
        border-radius: 6px;
        padding: 4px 8px 4px 8px;

        color: white;
    }

    .playerCountBubble > span {
        font-size: 14px;
    }

    .playerCountBubble > i {
        font-size: 9px;
        margin: 2px 7px 0 0;
    }

    .playerCountBubble.online > i {
        color: var(--online-color);
        text-shadow: 0px 0px 3px var(--online-shadow-color);
    }

    .playerCountBubble.offline > i {
        color: var(--offline-color);
    }

    .playerCountBubble.offline > span {
        color: var(--offline-color);
    }

    .playerCountBubble.loading > span {
        color: var(--offline-color);
    }

</style>
