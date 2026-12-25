<script setup lang="ts">
import { onMounted, onUnmounted } from 'vue'
import { RouterView } from 'vue-router'
import mcHeader from './components/mcHeader.vue'
import mcFooter from './components/mcFooter.vue'
import { useDesktopStore } from './stores/desktop'

const desktop = useDesktopStore()
let unsubscribe: (() => void) | undefined
let unmounted = false

onMounted(async () => {
  const api = window.lancube
  if (!api) return

  try {
    const cleanup = await api.subscribe((message) => {
      if (unmounted) return
      if (message.command === 'updateState') desktop.state = message.state
      else desktop.error = message.error
    })
    if (unmounted) {
      cleanup()
      return
    }
    unsubscribe = cleanup
    api.send({ command: 'requestStateUpdate' })
  } catch (error) {
    if (!unmounted) desktop.error = String(error)
  }
})

onUnmounted(() => {
  unmounted = true
  unsubscribe?.()
})
</script>
<template>
  <mcHeader />
  <RouterView />
  <mcFooter />
</template>

<style>

:root {
  --d-navH: 130px;
  --d-footerH: 72px;

  --logoH: 112px;

  --bodytext-color: #201f1f;
  --bodytext-lightcolor: #454343;

  --desktop-footerbutton-icon-height: 24px;
  --desktop-footerbutton-font-size: 16px;
  --desktop-footerbutton-caret-height: 11px;

  --bottomlink-inactive-color: #ffffff7f;
  --bottomlink-active-color: #ffffff;

  --body-bg: #e3e3e3;
/*
  --nav-dark-gradient: #110d28;
  --nav-light-gradient: #231759;

  --nav-dark-gradient: #201f1f;
  --nav-light-gradient: #454343;
*/
  --nav-light-gradient: #454343;
  --nav-dark-gradient: #201f1f;
  --footer-light-gradient: #454343;

  --card-dark-gradient: #8a8a8a;
  --card-light-gradient: #d1d1d1;

  --footer-dark-gradient: #121212;
  

/*
  --online-color: #50c989;
  --online-shadow-color: #50c989;
*/

  --online-color: #5de698;
  --online-shadow-color: #50c9b5;

  --offline-color: #585858;
  --offline-shadow-color: #313131;
}

body {
  background-color: var(--nav-dark-gradient)!important;
  margin: 0;
  height: 100vh;
  width: 100vw;
  overflow: hidden;
}

#app {
  
  width: 100vw!important;
  height: 100vh!important;
  overflow: hidden!important;

  display: flex;
  flex-direction: column;
  justify-content: space-between;
  align-items: center;
}

@media (max-width: 600px) {

}
</style>
