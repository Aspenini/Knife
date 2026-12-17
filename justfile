set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]

# Build a portable release (folder + zip) into target/dist
build:
    node scripts/package-portable.mjs
