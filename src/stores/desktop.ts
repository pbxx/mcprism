import { defineStore } from 'pinia'
import { computed, ref, shallowRef } from 'vue'
import { DEFAULT_PORT_RANGE } from '../../shared/desktop'
import type { DesktopState, PortRange } from '../../shared/desktop'

export const useDesktopStore = defineStore('desktop', () => {
  const state = shallowRef<DesktopState>()
  const error = ref('')
  const serverList = computed(() => state.value?.serverList ?? [])
  const activeServerIndex = computed(() => state.value?.activeServerIndex ?? -1)
  const activeServer = computed(() => serverList.value[activeServerIndex.value])
  const interfaceList = computed(() => state.value?.interfaceList ?? [])
  const localPortRange = computed<Readonly<PortRange>>(() => state.value?.localPortRange ?? DEFAULT_PORT_RANGE)
  const platform = computed(() => state.value?.platform)
  const legacyRakNet = computed(() => state.value?.legacyRakNet ?? true)
  const listeners = computed(() => state.value?.listeners ?? { netherNet: false, rakNet: false })
  const listenerErrors = computed(() => state.value?.listenerErrors)

  return { state, error, serverList, activeServerIndex, activeServer, interfaceList, localPortRange, platform, legacyRakNet, listeners, listenerErrors }
})
