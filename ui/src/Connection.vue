<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { api, confirmAction, openTelegram, refresh, useBusy } from './session'
import type { Status } from './models'
import Icon from './Icon.vue'
const props = defineProps<{ current: Status }>()
const { busy, error, run } = useBusy()
const draft = reactive({ ...props.current.proxy, password: '', clearPassword: false })
const appId = ref(props.current.apiId ? String(props.current.apiId) : ''),
  appHash = ref(''),
  auth = ref(''),
  feedback = ref('')
const credentials = ref(!props.current.hasApiHash)
const stages: Record<string, { kind: string; title: string; hint: string; type: string; complete: string }> =
  {
    WAIT_PHONE: {
      kind: 'phone',
      title: '手机号码',
      hint: '输入含国际区号的手机号',
      type: 'tel',
      complete: 'tel',
    },
    WAIT_CODE: {
      kind: 'code',
      title: 'Telegram 验证码',
      hint: '输入收到的验证码',
      type: 'text',
      complete: 'one-time-code',
    },
    WAIT_PASSWORD: {
      kind: 'password',
      title: '两步验证密码',
      hint: '输入 Telegram 两步验证密码',
      type: 'password',
      complete: 'current-password',
    },
    WAIT_EMAIL: { kind: 'email', title: '验证邮箱', hint: '输入邮箱地址', type: 'email', complete: 'email' },
    WAIT_EMAIL_CODE: {
      kind: 'emailCode',
      title: '邮箱验证码',
      hint: '输入收到的邮箱验证码',
      type: 'text',
      complete: 'one-time-code',
    },
  }
const pending = computed(() => stages[props.current.stage])
const running = computed(() => props.current.stage !== 'DISCONNECTED')
const custom = computed(() => draft.type === 'HTTP' || draft.type === 'SOCKS5')
const same = computed(() => {
  const s = props.current.proxy
  return (
    s.type === draft.type &&
    s.host === draft.host.trim() &&
    s.port === draft.port &&
    s.username === draft.username
  )
})
const canEdit = computed(() => !running.value || props.current.authorized)
const step = computed(() => (running.value ? 3 : credentials.value ? 1 : 2))
watch(
  () => props.current.stage,
  () => {
    auth.value = ''
    feedback.value = ''
    credentials.value = !props.current.hasApiHash
    error.value = ''
  },
)
watch(
  () => [draft.type, draft.host, draft.port, draft.username],
  () => {
    draft.password = ''
    draft.clearPassword = false
    feedback.value = ''
  },
)
function proxy() {
  if (!custom.value) return { type: draft.type }
  if (!draft.host.trim() || !Number.isInteger(draft.port) || draft.port < 1 || draft.port > 65535)
    throw new Error('请填写有效的代理地址与端口。')
  return {
    type: draft.type,
    host: draft.host.trim(),
    port: draft.port,
    username: draft.username,
    password: draft.password,
    clearPassword: draft.clearPassword,
  }
}
function test() {
  void run(async () => {
    feedback.value = ''
    const r = await api<{ message: string; milliseconds: number | null }>('testProxy', { proxy: proxy() })
    feedback.value =
      r.message + (r.milliseconds != null ? ' · ' + r.milliseconds + ' ms' : '') + '。当前设置尚未改变。'
  })
}
function next() {
  if (
    !appId.value.trim() ||
    !Number.isInteger(+appId.value) ||
    +appId.value < 1 ||
    +appId.value > 2147483647 ||
    ((!props.current.hasApiHash || appHash.value.trim()) && !/^[a-fA-F0-9]{32}$/.test(appHash.value.trim()))
  ) {
    error.value = '请填写有效的 API ID 和 API Hash。'
    return
  }
  error.value = ''
  credentials.value = false
}
function save() {
  void run(async () => {
    feedback.value = ''
    const input = running.value ? {} : { apiId: Number(appId.value), apiHash: appHash.value.trim() }
    try {
      await api('config', { ...input, proxy: proxy() })
      appHash.value = ''
      draft.password = ''
      draft.clearPassword = false
      if (!running.value) await api('connect')
      else feedback.value = '已保存代理设置。'
    } finally {
      await refresh()
    }
  })
}
function command(action: 'auth' | 'resend' | 'disconnect' | 'logout') {
  void run(async () => {
    if (
      action === 'logout' &&
      !(await confirmAction(
        '注销本机登录？',
        '将清除此设备的登录会话，之后需要重新验证账号。已保存文件保留。',
        '确认注销',
      ))
    )
      return
    if (
      action === 'disconnect' &&
      props.current.authorized &&
      !(await confirmAction(
        '断开 Telegram？',
        '当前任务将等待连接恢复，订阅暂停检查。保留登录会话，本次运行需手动重连。',
        '断开连接',
      ))
    )
      return
    const body = action === 'auth' ? { kind: pending.value?.kind, value: auth.value } : {}
    try {
      await api(action, body)
      auth.value = ''
    } finally {
      await refresh()
    }
  })
}
</script>
<template>
  <section class="box pad stack">
    <template v-if="!current.authorized">
      <h1>连接 Telegram</h1>
      <ol class="steps" aria-label="登录步骤">
        <li
          v-for="(s, i) in ['应用凭据', '联网方式', '账号验证']"
          :key="s"
          :aria-current="step === i + 1 ? 'step' : undefined"
          :class="{ current: step === i + 1, passed: step > i + 1 }"
        >
          <b>{{ i + 1 }}</b> {{ s }}
        </li>
      </ol>
    </template>
    <template v-else>
      <div class="spread">
        <h3 class="sectionTitle"><Icon name="plane" />{{ current.displayName || 'Telegram 账号' }}</h3>
        <span class="status" :class="{ good: current.online }">{{
          current.online ? '已连接' : '等待网络'
        }}</span>
      </div>
      <small>当前连接 · {{ current.effectiveProxy || '等待确认' }} · API ID {{ current.apiId }}</small>
    </template>
    <div class="alert" role="alert" v-if="!current.nativeLoaded && !current.error">
      未加载 TDLib，请检查本机安装包是否完整。
    </div>
    <div v-if="current.error" class="alert multiline" role="alert">{{ current.error }}</div>
    <form v-if="step === 1" class="stack" @submit.prevent="next">
      <p>
        使用你在
        <a href="https://my.telegram.org" target="_blank" rel="noopener noreferrer"
          @click="openTelegram" @auxclick.middle="openTelegram">Telegram 开发者页面</a>
        创建的应用凭据。稍后用自己的账号登录。
      </p>
      <label class="field"
        >API ID<input
          v-model.trim="appId"
          type="text"
          inputmode="numeric"
          maxlength="10"
          pattern="[0-9]+"
          required
          autocomplete="off"
      /></label>
      <label class="field"
        >API Hash<input
          type="password"
          v-model="appHash"
          autocomplete="off"
          maxlength="64"
          :placeholder="current.hasApiHash ? '已保存，留空保持原值' : '填写应用的 API Hash'"
          :required="!current.hasApiHash"
      /></label>
      <div class="spread">
        <small>资源台使用这组凭据连接 Telegram。</small
        ><button type="submit" class="primary">下一步<Icon name="right" /></button>
      </div>
    </form>
    <form v-else-if="canEdit" class="stack" @submit.prevent="save">
      <fieldset class="stack" :disabled="busy">
        <label class="field"
          >联网方式
          <select v-model="draft.type">
            <option value="SYSTEM">{{ current.platform === 'linux' ? '使用环境变量代理' : '使用系统代理' }}</option>
            <option value="DIRECT">直连</option>
            <option value="SOCKS5">SOCKS5</option>
            <option value="HTTP">HTTP 代理</option>
          </select>
        </label>
        <p class="sub" v-if="draft.type === 'SYSTEM'">
          <template v-if="current.platform === 'linux'">
            依次读取 https_proxy、http_proxy、all_proxy，也支持大写。未设置时直连。代理需要登录时，请手动填写。
          </template>
          <template v-else>读取当前用户的手动代理，未启用时直连。不会修改系统设置。</template>
        </p>
        <template v-if="custom">
          <div class="grid">
            <label class="field">代理地址<input v-model="draft.host" required autocomplete="off" /></label>
            <label class="field"
              >端口<input type="number" min="1" max="65535" required v-model.number="draft.port"
            /></label>
            <label class="field">用户名（选填）<input v-model="draft.username" autocomplete="off" /></label>
            <label class="field"
              >代理密码（选填）<input
                v-model="draft.password"
                type="password"
                autocomplete="off"
                :disabled="draft.clearPassword"
                :placeholder="same && current.proxy.hasPassword ? '已保存，留空保持原值' : ''"
            /></label>
          </div>
          <label class="choice" v-if="same && current.proxy.hasPassword"
            ><input type="checkbox" v-model="draft.clearPassword" />清除此代理已保存的密码</label
          >
        </template>
        <div class="actions">
          <button v-if="!current.authorized" type="button" @click="credentials = true">修改凭据</button>
          <button type="button" @click="test">测试连接</button>
          <button class="primary" type="submit" :disabled="!current.nativeLoaded">
            {{ current.authorized ? '保存并应用' : '保存并连接' }}
          </button>
        </div>
      </fieldset>
    </form>
    <template v-else>
      <p v-if="current.hint" class="info">{{ current.hint }}</p>
      <form class="stack" v-if="pending" @submit.prevent="command('auth')">
        <label class="field"
          >{{ pending.title
          }}<input
            :key="pending.kind"
            :type="pending.type"
            v-model="auth"
            :placeholder="pending.hint"
            required
            :autocomplete="pending.complete"
            :disabled="busy"
        /></label>
        <div class="actions">
          <button class="primary" :disabled="busy || !auth.trim()">
            {{ current.stage === 'WAIT_PHONE' ? '获取验证码' : '验证并继续' }}
          </button>
          <button
            v-if="current.canResend || current.resendIn"
            type="button"
            :disabled="!current.canResend || busy"
            @click="command('resend')"
          >
            {{ current.resendIn ? current.resendIn + ' 秒后可重发' : '重新发送验证码' }}
          </button>
        </div>
      </form>
      <p v-else-if="current.stage === 'ERROR'">连接未成功，请先断开并检查联网方式与应用凭据。</p>
      <p v-else-if="current.stage === 'WAIT_REGISTRATION'">请先使用 Telegram 官方客户端注册账号。</p>
      <p v-else-if="current.stage === 'WAIT_OTHER_DEVICE'">请在已登录的设备上确认登录。</p>
      <p v-else role="status">{{ current.stage === 'CLOSING' ? '正在断开连接…' : '正在连接 Telegram…' }}</p>
    </template>
    <p v-if="error" class="alert" role="alert">{{ error }}</p>
    <p v-if="feedback" class="info" role="status">{{ feedback }}</p>
    <div v-if="running && current.stage !== 'CLOSING'" class="actions">
      <button :disabled="busy" @click="command('disconnect')">
        {{ current.authorized ? '断开连接' : '取消登录' }}
      </button>
      <button v-if="current.authorized" class="danger ghost" :disabled="busy" @click="command('logout')">
        注销本机登录
      </button>
    </div>
    <small v-if="busy" role="status">正在处理，请稍候…</small>
  </section>
</template>
