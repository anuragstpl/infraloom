"""Pack vendor icon files, byte for byte, into the zips embedded in the app.
usage: build.py <pack-aws dir> <pack-azure dir> <aws resource icon dir> <kubernetes icons dir>"""
import json, sys, zipfile, pathlib, re
aws, azure, res, k8s = map(pathlib.Path, sys.argv[1:5])
here = pathlib.Path(__file__).parent
clean = lambda s: re.sub(r'\s+', ' ', re.sub(r'[/\\_]', ' ', s)).strip()
def pack(name, files):
    seen = set()
    with zipfile.ZipFile(here / f'{name}.zip', 'w', zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for cat, title, path in files:
            n = f'{clean(cat)}/{clean(title)}.svg'
            if n.lower() in seen: continue
            seen.add(n.lower())
            i = zipfile.ZipInfo(n, (2026, 1, 1, 0, 0, 0)); i.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(i, path.read_bytes())
    print(name, len(seen))
def squinch(d):
    for v in json.loads((d / 'pack.json').read_text())['icons'].values():
        yield v['category'], v['title'], d / 'icons' / v['file']
def resources():
    for p in sorted(res.rglob('*_48_Light.svg')):
        yield p.parent.parent.name.removeprefix('Res_').replace('-', ' ') + ' resources', p.stem.removeprefix('Res_').removesuffix('_48_Light').replace('-', ' '), p
K = dict(cm='ConfigMap', cronjob='CronJob', deploy='Deployment', ds='DaemonSet', hpa='HPA', ing='Ingress', job='Job', netpol='Network Policy', ns='Namespace', pod='Pod', pv='Persistent Volume', pvc='Persistent Volume Claim', rs='ReplicaSet', sa='Service Account', sc='Storage Class', secret='Secret', sts='StatefulSet', svc='Service', vol='Volume', crd='Custom Resource Definition', ep='Endpoints', role='Role', rb='RoleBinding', quota='Resource Quota', limits='Limit Range', user='User', group='Group')
def kube():
    for k, t in K.items(): yield 'Kubernetes', t, k8s / 'svg/resources/unlabeled' / f'{k}.svg'
    for p in sorted((k8s / 'svg').glob('*_components/unlabeled/*.svg')): yield 'Kubernetes components', dict(node='Node', etcd='etcd').get(p.stem, p.stem), p
pack('aws', [*squinch(aws), *resources()]); pack('azure', squinch(azure)); pack('k8s', kube())
