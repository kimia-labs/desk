# desk-server infra (AWS)

Terraform builds the AWS pieces; Ansible (over SSM, no SSH) installs Docker on the instance
and runs the image. One stack per environment (`staging`, `prod`), separate state keys.

```
internet ─▶ ALB :443 (ACM, WAF: rate per IP + AWS common rules, idle 120 s)
              └─▶ EC2 :8080 (ASG 1/1/1, private subnet, Docker + systemd) ─▶ RDS Postgres 17
                    └─▶ NAT ─▶ venues, Secrets Manager, ECR, CloudWatch, SSM
```

| Path | What |
|---|---|
| `terraform/bootstrap/` | state bucket + lock table (one-time, local state) |
| `terraform/*.tf` | main stack: network, alb (+WAF, cert), compute (ASG, role, SSM bucket), database, secrets, ecr, logs |
| `ansible/deploy.yml` | provision + deploy an image tag, waits for `/health` = 200 |
| `ansible/roles/desk_server/` | Docker, ECR cred helper, `/etc/desk-server/env` (0600), systemd unit |

Needs: Terraform >= 1.6, AWS CLI, Docker (buildx), Ansible + `pip install boto3 botocore`,
the AWS `session-manager-plugin`.

## First time (per environment)

Values in `<...>` come from `terraform output`. `ENV=staging` below.

1. **Bootstrap** (once per account):
   `cd terraform/bootstrap && terraform init && terraform apply -var region=<region> -var state_bucket_name=<unique-name>`
2. **Configure:** in `terraform/`, copy `backend.hcl.example` → `backend.hcl` and
   `terraform.tfvars.example` → `$ENV.tfvars`; fill region/domain. `terraform init -backend-config=backend.hcl`
3. **Cert + secret first** (the full apply waits until the cert is validated):
   `terraform apply -var-file=$ENV.tfvars -target=aws_acm_certificate.main -target=aws_secretsmanager_secret.app`
4. **Validate cert DNS:** add the `cert_validation_records` CNAMEs at your DNS provider.
5. **Put secrets** (never in tfvars/state; leading space keeps it out of shell history):
   ```sh
    aws secretsmanager put-secret-value --secret-id desk-server/$ENV/app --secret-string \
      '{"SOLANA_RPC_URL":"https://...","JUPITER_API_KEY":"...","PACIFICA_API_KEY":""}'
   ```
6. **Main apply:** `terraform apply -var-file=$ENV.tfvars` (RDS takes ~10 min). Then point
   `domain_name` at `alb_dns_name` (CNAME).
7. **Build + push** (from `main/`; tags are immutable, use the git sha):
   ```sh
   aws ecr get-login-password | docker login --username AWS --password-stdin ${ECR_REPO_URL%%/*}
   docker build --platform linux/arm64 -f server/Dockerfile -t $ECR_REPO_URL:$TAG .
   docker push $ECR_REPO_URL:$TAG
   ```
8. **Deploy:** `cd ansible && ansible-galaxy collection install -r requirements.yml && AWS_REGION=<region> ansible-playbook deploy.yml -e env=$ENV -e image_tag=$TAG`

Later deploys: steps 7 + 8. Secret change: step 5 + rerun 8 (rewrites the env file, restarts).
Shell on the box: `aws ssm start-session --target <instance-id>`.

## Notes

- **One instance**, so a deploy restarts in place: a few seconds of downtime, clients get
  close `1001` and reconnect. Rolling = trivial now; `serial: 1` once there are more.
- **ASG health is EC2-only**: a replaced instance is empty until `deploy.yml` reruns
  (systemd restarts a crashed container). Bake provisioning into user data if that bites.
- `TRUST_PROXY=1` is safe: port 8080 only accepts the ALB security group.
- RDS master password is generated and rotated by RDS in Secrets Manager; the env file
  only picks up a rotated password on the next `deploy.yml` run (rerun after a rotation).
- prod: RDS + ALB deletion protection on; RDS final snapshot on destroy.

## Cost (rough, per environment per month, us-east-1, light traffic)

| | $ |
|---|---|
| NAT gateway (single; one AZ = egress SPOF) + data | ~35 |
| ALB | ~20 |
| Public IPv4 (ALB x2, NAT) | ~11 |
| EC2 t4g.small + 20 GB gp3 | ~14 |
| RDS db.t4g.micro single-AZ + 20 GB + backups | ~15 |
| WAF (ACL + 2 rules + requests) | ~8 |
| Secrets, ECR, CloudWatch logs | ~3 |
| **Total** | **~105** |

## Later

- More than one server: needs NATS (or similar) between hubs first (server README, Limits);
  then ASG > 1, ELB health checks with user-data provisioning, `serial: 1` in Ansible.
- NAT per AZ, RDS multi-AZ for prod HA; VPC endpoints to cut NAT data cost.
- Route53 (alias + automatic cert validation) once the domain is known.
- CI pipeline for build/push/deploy; ALB access logs; CloudWatch alarms.
