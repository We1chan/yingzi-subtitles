"""Persist first-run installation choices without replacing existing API preferences or secrets."""
import argparse
import json
import os
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def configure(path, profile, device):
    if profile not in {'original', 'online', 'local'} or device not in {'cpu', 'cuda'}:
        raise ValueError('安装方式或设备无效。')
    path = Path(path)
    data = json.loads(path.read_text(encoding='utf-8')) if path.exists() else {}
    if not isinstance(data, dict):
        raise ValueError('本机设置格式无效，已保留原文件。')
    data['installation_profile'] = profile
    data['installation_device'] = device
    data.setdefault('translation_backend', 'online' if profile == 'online' else 'local')
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        temp = Path(f.name)
    try:
        temp.write_text(json.dumps(data, ensure_ascii=False, indent=2), encoding='utf-8')
        os.replace(temp, path)
    finally:
        temp.unlink(missing_ok=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--profile', required=True, choices=('original', 'online', 'local'))
    parser.add_argument('--device', required=True, choices=('cpu', 'cuda'))
    args = parser.parse_args()
    configure(ROOT / 'settings.json', args.profile, args.device)
