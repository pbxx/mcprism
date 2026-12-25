<script setup lang="ts">
import { storeToRefs } from 'pinia'
import { useDesktopStore } from '../../stores/desktop'

const { listeners, legacyRakNet, listenerErrors } = storeToRefs(useDesktopStore())
</script>

<template>
    <div class="prs-container">
        <span>NetherNet</span>
        <span class="prs-statusDisplay" :class="{ active: listeners.netherNet }">{{ listeners.netherNet ? 'active' : listenerErrors?.netherNet ? 'retrying' : 'inactive' }}</span>
        <span>RakNet</span>
        <span class="prs-statusDisplay" :class="{ active: listeners.rakNet }">{{ listeners.rakNet ? 'active' : listenerErrors?.rakNet ? 'retrying' : legacyRakNet ? 'inactive' : 'off' }}</span>
    </div>
</template>

<style>
.prs-container {
    width: 100%;
    height: 28px;
    background: linear-gradient(0deg, #060606, #0e0e0e);
    display: flex;
    align-items: center;
    padding: 0 18px 0 18px;
    margin-bottom: 14px;

}

.prs-container span {
    font-size: 14px!important;
    padding-bottom: 3px;
    color: white;
    margin-right: 8px;
}

.prs-container i {
    font-size: 12px!important;
    color: #b6b6b6;
    margin-right: 8px;
    padding-bottom: 3px;
}

.prs-statusDisplay {
    font-weight: 700;
    color: #6b6b6b!important;
}

.prs-statusDisplay.active {
    color: var(--online-color)!important;
    /*text-shadow: 0px 0px 3px var(--online-shadow-color);*/
}
</style>
