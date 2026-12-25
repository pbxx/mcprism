<script setup lang="ts">
import { ref } from 'vue'
import { storeToRefs } from 'pinia'
import proxyStatusBar from '../components/serverlist/proxyStatus.vue'
import serverObject from '../components/serverlist/serverObject.vue'
import serverDivider from '../components/serverlist/serverlist-divider.vue'
import { useDesktopStore } from '../stores/desktop'

const { serverList, activeServer, activeServerIndex, listenerErrors, error: displayError } = storeToRefs(useDesktopStore())
const serverAddress = ref('')

function addServer() {
    if (!serverAddress.value) {
        displayError.value = 'No server address entered!'
        return
    }
    displayError.value = ''
    window.lancube?.send({ command: 'addServer', address: serverAddress.value, name: "Donnie's Minecraft Server" })
    serverAddress.value = ''
}
</script>

<template>
    <div class="mcPage">
        <div class="sl-top">
            <proxyStatusBar></proxyStatusBar>
            <h1>My Servers</h1>
            <div class="input-group mb-3">
                <input type="text" v-model="serverAddress" class="form-control" placeholder="Enter server address here" aria-label="Enter server address here" aria-describedby="button-addon1">
                <button class="btn btn-success addServerButton" type="button" id="button-addon1" @click="addServer"><i class="bi bi-plus"></i>Add Server</button>
            </div>
        </div>
        <div class="sl-bottom">
            <div v-if="displayError" class="errortext">
                <button type="button" class="btn-close float-end" aria-label="Dismiss error" @click="displayError = ''"></button>
                <p role="alert">{{displayError}}</p>
            </div>
            <div v-if="listenerErrors?.netherNet || listenerErrors?.rakNet" class="errortext" role="status">
                <p v-if="listenerErrors.netherNet">NetherNet: {{ listenerErrors.netherNet }}</p>
                <p v-if="listenerErrors.rakNet">RakNet: {{ listenerErrors.rakNet }}</p>
            </div>
            <serverDivider v-if="serverList.length > 0" text="Active Server"/>
            <div class="activeServerList">
                <serverObject v-if="serverList.length > 0" :server="activeServer" :index="activeServerIndex" is-active-server-display />
            </div>
            <serverDivider v-if="serverList.length > 0" text="Saved Servers"/>
            <div v-if="serverList.length > 0" class="serverList">
                <serverObject v-for="(server, index) in serverList" :key="index" :server="server" :index="index" />
                
                
            </div>
            <div v-else class="noServers">
                
                <p>No servers added yet! Click the add button to add one</p>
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
        height: 138px;
        
    }
    .sl-bottom {
        height: calc(100% - 138px);
        overflow-x: hidden;
        overflow-y: auto;
        padding: 18px 18px 0 18px;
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

    .activeServerList p {
        color: var(--bodytext-color);
        font-size: 14px;
        font-family: "Open Sans Regular";
        padding: 8px 18px 0 18px;
    }

    .errortext {
        padding: 0 22px 0 22px;
        color: red;
        font-size: 14px;
        white-space: pre-line;
        overflow-wrap: anywhere;
    }

    
</style>
