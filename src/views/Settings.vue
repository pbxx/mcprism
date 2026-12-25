<script setup lang="ts">
import { ref, watch } from 'vue'
import { storeToRefs } from 'pinia'
import { isPortRange, NETHERNET_PORT } from '../../shared/desktop'
import { useDesktopStore } from '../stores/desktop'
import proxyStatusBar from '../components/serverlist/proxyStatus.vue'
import serverDivider from '../components/serverlist/serverlist-divider.vue'

const { interfaceList, localPortRange, legacyRakNet, listenerErrors, error } = storeToRefs(useDesktopStore())
const lowPort = ref<number | string>(localPortRange.value[0])
const highPort = ref<number | string>(localPortRange.value[1])
const listenerProgram = import.meta.env.MODE === 'tauri' ? 'MCPrism Candidate' : 'nethernet-proxy'

watch(localPortRange, ([low, high]) => {
    lowPort.value = low
    highPort.value = high
})

function selectInterface(event: Event) {
    if (!(event.target instanceof HTMLSelectElement)) return
    error.value = ''
    window.mcprism?.send({ command: 'selectInterface', index: event.target.selectedIndex })
}

function selectPortRange() {
    const newLocalPortRange = [lowPort.value, highPort.value]
    if (!isPortRange(newLocalPortRange)) {
        error.value = 'Enter a range from 0 to 65535 with a port other than 7551 or 19132.'
        return
    }
    error.value = ''
    window.mcprism?.send({ command: 'selectPortRange', newLocalPortRange })
}

function setLegacyRakNet(event: Event) {
    if (!(event.target instanceof HTMLInputElement)) return
    error.value = ''
    window.mcprism?.send({ command: 'setLegacyRakNet', enabled: event.target.checked })
}
</script>

<template>
    <div class="mcPage">
        <div class="sl-top">
            <proxyStatusBar></proxyStatusBar>
            <h1>Settings</h1>
        </div>
        <div class="sl-bottom">
            <serverDivider text="Network adapter"/>
            <div class="settingsObject">
                <!--<p v-if="activeServerIndex != null && serverList.length">No active servers. Click the activate button on a server to begin. </p>-->
                <select v-if="interfaceList.length > 0" class="form-select" size="4" aria-label="Network adapter for both listeners" @change="selectInterface">
                    <option v-for="iface in interfaceList" :key="`${iface.ifKey}:${iface.ipv4}`" :selected="iface.selected">{{iface.ifKey === 'default' ? 'All adapters' : `${iface.ipv4} (${iface.ifKey})`}}</option>
                </select>
                <p v-else class="error">There was a problem loading your system's network adapters...</p>
            </div>
            <serverDivider text="NetherNet"/>
            <p class="settingsNote">
                NetherNet is always on when a server is active. Allow inbound UDP from your local network
                for {{ listenerProgram }}: port {{ NETHERNET_PORT }} for discovery and additional
                UDP ports automatically chosen for WebRTC joins.
            </p>
            <p v-if="listenerErrors?.netherNet" class="error" role="status">{{ listenerErrors.netherNet }}</p>
            <serverDivider text="Legacy RakNet"/>
            <div class="form-check form-switch">
                <input id="legacy-raknet" class="form-check-input" type="checkbox" role="switch" :checked="legacyRakNet" @change="setLegacyRakNet">
                <label class="form-check-label" for="legacy-raknet">Legacy RakNet listener</label>
            </div>
            <p class="settingsNote">RakNet uses UDP 19132 and a secondary port from this range.</p>
            <p v-if="listenerErrors?.rakNet" class="error" role="status">{{ listenerErrors.rakNet }}</p>
            <div class="settingsObject portRange">
                <!--<p v-if="activeServerIndex != null && serverList.length">No active servers. Click the activate button on a server to begin. </p>-->
                <input type="number" class="form-control" aria-label="Lowest RakNet port" v-model="lowPort" min="0" max="65535" @change="selectPortRange">
                <span> - </span>
                <input type="number" class="form-control" aria-label="Highest RakNet port" v-model="highPort" min="0" max="65535" @change="selectPortRange">
            </div>
            <p class="settingsNote"><em>All changes are applied and saved automatically!</em></p>
            <div v-if="error">
                <button type="button" class="btn-close float-end" aria-label="Dismiss error" @click="error = ''"></button>
                <p class="error" role="alert">{{ error }}</p>
            </div>
        </div>
    </div>
</template>

<style scoped>
    .mcPage {
        width: calc(100vw - 2px)!important;
        height: calc(98vh - (var(--d-navH) + var(--d-footerH)));

        background-color: var(--body-bg)!important;
        border-radius: 0px;
        

        /* flex-grow: 1!important; */
        max-height: 100%!important;
        overflow-x: hidden;
        overflow-y: hidden;
    }

    .sl-top h1 {
        color: var(--bodytext-lightcolor);
        font-size: 24px;
        font-weight: 300;
        font-family: "Open Sans Regular";
        padding: 0 18px 0 18px;
        margin-bottom: 12px;
        margin-right: 18px;
    }

    .input-group {
        padding: 0 18px 0 18px;
    }

    .sl-top {
        background-color: white;
        height: 88px;
        
    }
    .sl-bottom {
        height: calc(100% - 88px);
        overflow-x: hidden;
        overflow-y: auto;
        padding: 18px 18px 12px;
    }

    .sl-bottom > .sl-divider {
        margin-bottom: 6px;
    }

    .sl-bottom > .form-check {
        margin-bottom: 8px;
    }

    .addServerButton > i {
        font-size: 16px;
    }

    .noServers p {
        color: var(--bodytext-color);
        font-size: 14px;
        font-family: "Open Sans Regular";
        padding: 8px 18px 0 18px;
    }

    .settingsObject {
        width: 100%;
        display: flex;
        flex-direction: column;
        align-items: center;
        padding: 0 18px;
        margin-bottom: 16px;
    }


    .settingsObject p {
        color: var(--bodytext-color);
        font-size: 14px;
        font-family: "Open Sans Regular";
        padding: 0 18px;
        margin-bottom: 0;
    }

    
    .settingsObject.portRange {
        flex-direction: row;
        justify-content: center;
        margin-bottom: 12px;
    }

    .settingsObject.portRange input {
        width: 25vw;
        
    }

    .settingsObject.portRange span {
        font-size: 12px;
        margin: 0 8px 0 8px;
    }

    .ifSubtitle {
        color: #888!important;
        font-size: 10px!important;
    }

    .settingsNote {
        padding: 0 18px;
        font-size: 12.9px;
        text-align: center;
        margin-bottom: 12px;
    }

    .settingsNote:last-child {
        margin-bottom: 0;
    }

    

    
</style>
