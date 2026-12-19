set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Build a release into target/dist: a portable folder and zip, plus an installer on Windows
build:
    node scripts/package.mjs
