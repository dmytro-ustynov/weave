# 9. Profiles, proxies and fingerprints

Sites tell visitors apart by their cookies, their IP address and dozens of
small browser details: screen size, language, time zone, graphics card and
so on. A **profile** keeps all of that together and the same on every run,
so each account looks like one steady, real person.

## What a profile holds

- **Cookies and storage**: logins survive between runs, in the profile's own
  Chrome data folder.
- **Proxy**: `http://user:pass@1.2.3.4:8080` or `socks5://…`. Put the
  password in a secret: `http://user:{{secret:proxy-pass}}@1.2.3.4:8080`.
- **Fingerprint**: a preset (`mac-chrome`, `win-chrome`, `linux-chrome`)
  picks one believable machine (screen, CPU cores, memory, graphics card, OS
  version) and saves it into the profile.
- **locale** and **time zone**: e.g. `uk-UA` and `Europe/Kyiv`. Set either to
  `auto-from-proxy` to match wherever the proxy exits; the lookup goes
  through the proxy when the browser starts.
- **tags**: groups such as `shop` or `ua`, so a run can use "any profile
  tagged shop".
- **browser**: a pinned Chrome version, or your installed Chrome.

## Making profiles

On the **Profiles** page, fill in **New profile** and click **Create profile**.

> 📷 **Screenshot:** the Profiles page with the New profile form and the list.

From the command line:

```sh
weave profile create shop-1 --preset win-chrome --tags shop \
  --proxy "http://user:{{secret:proxy-pass}}@1.2.3.4:8080" \
  --locale auto-from-proxy --timezone auto-from-proxy
```

Check what sites will see: run the example `whoami` or `fingerprint-check`
scenario with the profile.

## Using profiles in runs

- In the run dialog, tick the profiles jobs may use.
- In a schedule, give a tag.
- In a scenario, set **profile** in its JSON (`"profile": {"use": "shop-1"}`).

Each job borrows a free profile and gives it back when it ends, so one
profile is never used by two jobs at once. With 5 profiles, at most 5 jobs
run at the same time.

## Stealth

Every browser Weave starts hides the usual signs of automation: no
automation switch, `navigator.webdriver` is false, the user agent, platform,
client hints and language agree with each other, and canvas and audio
readouts get small noise that stays the same per profile. Fonts and real GPU
drawing still come from the computer, so a Mac preset on a Linux server is
easier to spot than a Linux one.

## Pinned browser versions

Chrome updates itself. To keep a profile on one version, download a build
under **Pinned browsers** on the Profiles page and choose it in the
profile's **browser** field. Move to a newer build every month or two:
very old versions are rare among real users.

Next: [Debugging](10-debugging.md)
