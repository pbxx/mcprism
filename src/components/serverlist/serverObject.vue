<script setup lang="ts">
import { shallowRef, watch } from 'vue'
import { storeToRefs } from 'pinia'
import type { SavedServer, ServerInfo } from '../../../shared/desktop'
import { useDesktopStore } from '../../stores/desktop'
import playerCountBubble from './playerCountBubble.vue'
import nameInfochip from './nameInfochip.vue'

const props = defineProps<{
    server?: SavedServer
    index: number
    isActiveServerDisplay?: boolean
}>()
const info = shallowRef<ServerInfo>()
const { listeners, legacyRakNet, error } = storeToRefs(useDesktopStore())

watch(() => props.server?.address, async (address, _previous, onCleanup) => {
    info.value = undefined
    if (!address || !window.mcprism) return

    let current = true
    onCleanup(() => { current = false })
    try {
        const result = await window.mcprism.getServerInfo(address)
        if (current) info.value = result
    } catch {
        if (current) info.value = { online: false, serverMotd: '', players: '' }
    }
}, { immediate: true })

function deactivateProxy() {
    error.value = ''
    window.mcprism?.send({ command: 'deactivateProxy' })
}

function activateProxy() {
    error.value = ''
    window.mcprism?.send({ command: 'activateProxy', index: props.index })
}

function retryListeners() {
    error.value = ''
    window.mcprism?.send({ command: 'retryListeners' })
}

function deleteServer() {
    error.value = ''
    window.mcprism?.send({ command: 'deleteServer', index: props.index })
}

function serverSettings() {
    console.log(`Server settings requested for index ${props.index}`)
}
</script>

<template>
    <div v-if="isActiveServerDisplay && !server" class="serverObject inactive">
        <div class="so-inactive-textbox">
            <h2>No server active</h2>
            <p>Click the <i class="bi bi-power"></i> button on a server below to start the proxy</p>
        </div>
    </div>
    <div v-else-if="server && (isActiveServerDisplay || !server.active)" class="serverObject" :class="{ active: isActiveServerDisplay }">
        <div class="so-stack">
            <div class="ic-left">
                <img src="../../assets/img/mc-block.png" />
            </div>
            <div class="ic-right">
                <nameInfochip :server-motd="info?.serverMotd ?? 'Loading server info...'" />
                <div class="srv-infoChip">
                    <span class="label">Address:</span>
                    <span class="data">{{server.address}}</span>
                </div>
            </div>
        </div>
        <div v-if="isActiveServerDisplay" class="so-stack buttonstack">
            <button v-if="!listeners.netherNet || (legacyRakNet && !listeners.rakNet)" type="button" class="btn btn-secondary btn-sm" title="Retry listeners" aria-label="Retry listeners" @click="retryListeners"><i class="bi bi-arrow-clockwise"></i></button>
            <button type="button" class="btn btn-secondary btn-sm" title="Deactivate server" aria-label="Deactivate server" @click="deactivateProxy"><i class="bi bi-power"></i></button>
        </div>
        <div v-else class="so-stack buttonstack">
            <button type="button" class="btn btn-success btn-sm" @click="activateProxy"><i class="bi bi-power"></i></button>
            <button type="button" class="btn btn-secondary btn-sm" @click="serverSettings"><i class="bi bi-gear-fill"></i></button>
            <button type="button" class="btn btn-danger btn-sm" @click="deleteServer"><i class="bi bi-trash-fill"></i></button>
        </div>
        <playerCountBubble :info="info" />
    </div>
</template>

<style>
    .serverObject {
        background-color: #c8c8c8;
        border-radius: 9px;
        margin: 9px 18px 12px 18px;
        padding: 12px;
        display: grid;
        box-shadow: 0px 0px 24px -7px rgba(0,0,0,0.75);
        position: relative;
    }

    .serverObject.inactive {
        background: linear-gradient(0deg, #515e6b, #6d7e8e);
        padding: 8px;
    }

    .serverObject.active {
        /*background: linear-gradient(0deg, #47475c, #718191);*/
        background: linear-gradient(0deg, #121212, #2b2e4b);
        box-shadow: 0px 0px 24px -7px rgba(0,0,0,0.75);
    }

    .so-stack {
        grid-column: 1;
        grid-row: 1;
        display: flex;
    }

    .so-stack > .ic-left img {
        height: 68px;
        border-radius: 4px;

    }

    .so-stack > .ic-right {
        display: flex;
        flex-direction: column;
        font-family: "Open Sans Regular";

    }
    

    .buttonstack {
        align-items: flex-end;
        justify-content: flex-end;
        display: none;
    }

    .serverObject:hover .buttonstack {
        display: flex;
    }

    .buttonstack > button {
        margin-left: 4px;
    }

    .so-inactive-textbox {
        width:100%;
        flex-grow: 1;
        border-style: dashed;
        border-color: #7e868f;
        border-radius: 7px;
        display: flex;
        flex-direction: column;
        align-items: center;
        
    }

    .so-inactive-textbox h2 {
        color: #9faab6;
        font-size: 17px;
        text-align: center;
        margin-top: 7px;
        margin-bottom: 2px;
    }

    .so-inactive-textbox p {
        color: #7e868f;
        font-size: 15px;
        text-align: center;
        margin-bottom: 4px;
    }

    .srv-infoChip {
        display: flex;
        flex-direction: column;
        font-family: "Open Sans Regular";
        padding: 0 8px 0 8px;
        flex-grow: 1;

        overflow: hidden;
        white-space: nowrap;

    }

    .srv-infoChip > .label {
        color: var(--bodytext-color);
        font-size: 10px;
        font-weight: 700;
        
    }

    .serverObject.active .srv-infoChip > .label {
        color: #e3e3e3!important;
    }

    .srv-infoChip > .data {
        color: var(--bodytext-color);
        font-size: 12.9px;
        font-weight: 500;
        margin-left: 4px;
        margin-top: -3px;

        
    }

    .serverObject.active .srv-infoChip > .data {
        color: #e8e8e8!important;
        
    }

    .so-buttonbox {
        flex-direction: row-reverse;
        align-items: flex-end;
    }

    

</style>
