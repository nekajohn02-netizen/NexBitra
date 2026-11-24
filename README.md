# NexBitra

نظام تشغيل مستقل بـ **Rust + Assembly** مع لغة **Nex** وصيغة تطبيقات **`.nex`**.
الخطة الكاملة: [`docs/MASTER_PLAN.md`](docs/MASTER_PLAN.md)

```
kernel/            النواة (Assembly boot + Rust no_std): interrupts, scheduler, PMM/VMM, syscalls, shell
user/nexrt/        مفسّر Nex يعمل في ring 3 (عملية معزولة)
crates/nexalloc/   allocator مشترك بين النواة وفضاء المستخدم
crates/nexfs/      NexFS: نظام ملفات آمن ضد الانقطاع + checksums
crates/nexnet/     Ethernet/ARP/IPv4/ICMP/UDP/DHCP/DNS/TCP
tools/nexfs/       mkfs / ls / put / get / fsck لصور الأقراص
crates/nexlang/    لغة Nex (lexer, parser, interpreter) — no_std
crates/nexpkg/     صيغة .nex + SHA-256 — no_std
tools/nexc/        run / check / REPL على الجهاز المضيف
tools/nexpkg/      pack / inspect / verify / run
examples/hello/    أول تطبيق .nex
scripts/           build.sh, run.sh
```

## تشغيل
```bash
# المتطلبات: rustup nightly + target x86_64-unknown-none، qemu-system-x86, binutils
./scripts/build.sh
./scripts/run.sh          # نافذة QEMU + serial
./scripts/run.sh --nox    # في الـ terminal فقط
cargo test                # اختبارات اللغة والحزم
```
داخل `nsh` (شبكة: `ifconfig`, `ping`, `resolve`, `fetch`, `httpd`؛ تخزين: `ls`, `cat`, `write`, `df`, `fsck`): `help`, `sysinfo`, `nex 6*7`, `repl`, `pkg run hello`, `usertest` (هجمات على النواة)، `spawn`/`ps`/`kill`.
اختبار آلي للنواة: `printf 'usertest\\npoweroff\\n' | scripts/qtest.sh`
