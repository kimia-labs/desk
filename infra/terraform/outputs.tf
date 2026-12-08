output "alb_dns_name" {
  description = "Point domain_name at this (CNAME, or alias if Route53)."
  value       = aws_lb.main.dns_name
}

output "cert_validation_records" {
  description = "Create these CNAMEs in your DNS so ACM can issue the cert."
  value = [for o in aws_acm_certificate.main.domain_validation_options : {
    name  = o.resource_record_name
    type  = o.resource_record_type
    value = o.resource_record_value
  }]
}

output "ecr_repo_url" {
  value = aws_ecr_repository.app.repository_url
}

output "rds_endpoint" {
  value = aws_db_instance.main.endpoint
}

output "rds_master_secret_arn" {
  value = aws_db_instance.main.master_user_secret[0].secret_arn
}

output "app_secret_arn" {
  value = aws_secretsmanager_secret.app.arn
}

output "asg_name" {
  value = aws_autoscaling_group.app.name
}

output "ssm_bucket" {
  description = "Ansible aws_ssm file-transfer bucket."
  value       = aws_s3_bucket.ssm.id
}
