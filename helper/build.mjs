import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, readdirSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const source = fileURLToPath(new URL('.', import.meta.url))
const upstream = 'https://github.com/FlowLabsWorks/NetherNetProxy.git'
const revision = '2dd77a2c34402c264b5da4b495ce7adc0a32b390' // v0.2.1
const platformKeys = { win32: 'win', darwin: 'mac', linux: 'linux' }
const goPlatforms = { win: 'windows', mac: 'darwin', linux: 'linux' }
const goArchitectures = { x64: 'amd64', arm64: 'arm64' }

function build(platform, arch) {
  const GOOS = goPlatforms[platform]
  const GOARCH = goArchitectures[arch]
  if (!GOOS || !GOARCH) throw new Error(`No NetherNet helper build for ${platform}/${arch}`)

  const cwd = mkdtempSync(join(tmpdir(), 'mcprism-helper-'))
  const output = join(source, '..', 'helper-dist', `${platform}-${arch}`)
  const options = { cwd, env: { ...process.env, GOOS, GOARCH, CGO_ENABLED: '0' }, encoding: 'utf8' }
  const run = (file, args) => execFileSync(file, args, { ...options, stdio: ['ignore', 'pipe', 'inherit'] }).trim()
  const command = './cmd/nethernet-proxy'
  try {
    run('git', ['init', '--quiet'])
    run('git', ['config', 'core.autocrlf', 'false'])
    run('git', ['fetch', '--quiet', '--depth=1', upstream, revision])
    run('git', ['checkout', '--quiet', '--detach', revision])
    run('git', ['apply', join(source, 'nethernet-proxy.patch')])
    for (const file of readdirSync(source).filter((file) => file.endsWith('.go'))) {
      copyFileSync(join(source, file), join(cwd, command, file))
    }

    const prepared = join(cwd, 'mcprism-output')
    const notices = join(prepared, 'licenses')
    mkdirSync(notices, { recursive: true })
    const executable = GOOS === 'windows' ? 'nethernet-proxy.exe' : 'nethernet-proxy'
    run('go', ['build', '-trimpath', '-ldflags', `-X main.version=v0.2.1-mcprism`, '-o', join(prepared, executable), command])
    copyFileSync(join(cwd, 'LICENSE'), join(notices, 'NetherNetProxy.txt'))
    copyFileSync(join(cwd, 'THIRD_PARTY_NOTICES.md'), join(notices, 'THIRD_PARTY_NOTICES.md'))
    copyFileSync(join(run('go', ['env', 'GOROOT']), 'LICENSE'), join(notices, 'Go.txt'))
    const dependencies = run('go', ['list', '-deps', '-f', '{{if .Module}}{{if not .Module.Main}}{{.Module.Path}}{{end}}{{end}}', command])
    for (const dependency of new Set(dependencies.split(/\r?\n/).filter(Boolean))) {
      const { Dir, Version } = JSON.parse(run('go', ['list', '-m', '-json', dependency]))
      copyFileSync(join(Dir, 'LICENSE'), join(notices, `${dependency.replaceAll('/', '_')}@${Version}.txt`))
    }

    rmSync(join(output, 'licenses'), { recursive: true, force: true })
    mkdirSync(join(output, 'licenses'), { recursive: true })
    for (const file of readdirSync(notices)) {
      writeFileSync(join(output, 'licenses', file), readFileSync(join(notices, file)))
    }
    copyFileSync(join(prepared, executable), join(output, executable))
  } finally {
    rmSync(cwd, { recursive: true, force: true })
  }
}

// electron-builder calls this for each target, including cross-built packages.
export default async function beforePack(context) {
  const { Arch } = await import('electron-builder')
  build(context.packager.platform.buildConfigurationKey, Arch[context.arch])
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  build(process.argv[2] ?? platformKeys[process.platform], process.argv[3] ?? process.arch)
}
