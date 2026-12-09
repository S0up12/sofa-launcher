# Deploying sofalauncher.com

Static Vite + Svelte site in `site/`, hosted on Netlify, domain registered at TransIP.
Build settings live in `/netlify.toml` (base `site`, `npm ci && npm run build`, publish `dist`).

## 1. Netlify site
1. app.netlify.com → Add new project → Import from Git → GitHub → `S0up12/sofa-launcher`
   (grant the Netlify GitHub app access to the repo).
2. Leave build settings empty: `netlify.toml` sets them. Deploy. You get `<name>.netlify.app`.
3. Project configuration → Domain management → Add a domain → `sofalauncher.com`.

## 2. DNS: pick one

### A. Netlify DNS (recommended)
Apex on Netlify's CDN, automatic HTTPS, www handled for you.
1. In Netlify: Domain management → `sofalauncher.com` → Options → Set up Netlify DNS.
   Netlify shows 4 nameservers (`dns1.p0X.nsone.net` … `dns4.p0X.nsone.net`).
2. If the domain has email or other records at TransIP (MX, TXT/SPF, DKIM), add them in
   Netlify DNS first.
3. TransIP control panel → Domains → sofalauncher.com:
   - turn **DNSSEC off** first (otherwise the domain stops resolving after the switch);
   - Nameservers → "Use other nameservers" → enter Netlify's four.
4. Wait for propagation (minutes to a few hours). Netlify then issues the Let's Encrypt
   certificate. Turn on "Force HTTPS" (on by default).

### B. Keep DNS at TransIP
1. TransIP → Domains → sofalauncher.com → DNS (turn off "TransIP settings" if the panel
   forces its own records):
   - `@`   ALIAS  `apex-loadbalancer.netlify.com.` (or, without ALIAS: `@` A `75.2.60.5`)
   - `www` CNAME `<name>.netlify.app.`
   - remove any other `@`/`www` A/AAAA records (Netlify's load balancer has no IPv6).
2. In Netlify, make `sofalauncher.com` the primary domain; `www` redirects to it.
   Note: with external DNS the apex doesn't get CDN routing; Netlify suggests www as primary
   in that case.

## security.txt
`public/.well-known/security.txt` has an `Expires` date (RFC 9116): bump it before it passes (now 2027-12-01).

## 3. Check
```powershell
Resolve-DnsName sofalauncher.com
Resolve-DnsName www.sofalauncher.com
```
Then open https://sofalauncher.com and check the padlock.

## Local
```powershell
npm ci; npm run dev     # http://localhost:5173
npm run build; npm run preview
```
