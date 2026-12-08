# One EC2 instance (ASG 1/1/1 for self-healing) in a private subnet, behind the ALB.
# No SSH key, no port 22: access + Ansible go through SSM Session Manager.

data "aws_caller_identity" "current" {}

data "aws_ssm_parameter" "al2023_arm64" {
  name = "/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-arm64"
}

# --- Instance role -------------------------------------------------------------------------

resource "aws_iam_role" "app" {
  name = local.name
  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [{
      Effect    = "Allow"
      Principal = { Service = "ec2.amazonaws.com" }
      Action    = "sts:AssumeRole"
    }]
  })
}

resource "aws_iam_role_policy_attachment" "ssm" {
  role       = aws_iam_role.app.name
  policy_arn = "arn:aws:iam::aws:policy/AmazonSSMManagedInstanceCore"
}

resource "aws_iam_role_policy" "app" {
  name = "app"
  role = aws_iam_role.app.id
  policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Sid    = "Secrets"
        Effect = "Allow"
        Action = "secretsmanager:GetSecretValue"
        Resource = [
          aws_secretsmanager_secret.app.arn,
          aws_db_instance.main.master_user_secret[0].secret_arn,
        ]
      },
      {
        Sid      = "EcrAuth"
        Effect   = "Allow"
        Action   = "ecr:GetAuthorizationToken"
        Resource = "*"
      },
      {
        Sid    = "EcrPull"
        Effect = "Allow"
        Action = [
          "ecr:BatchGetImage",
          "ecr:GetDownloadUrlForLayer",
          "ecr:BatchCheckLayerAvailability",
        ]
        Resource = aws_ecr_repository.app.arn
      },
      {
        Sid      = "Logs"
        Effect   = "Allow"
        Action   = ["logs:CreateLogStream", "logs:PutLogEvents"]
        Resource = "${aws_cloudwatch_log_group.app.arn}:*"
      },
      {
        Sid      = "AnsibleSsmTransfer"
        Effect   = "Allow"
        Action   = ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]
        Resource = "${aws_s3_bucket.ssm.arn}/*"
      },
    ]
  })
}

resource "aws_iam_instance_profile" "app" {
  name = local.name
  role = aws_iam_role.app.name
}

# --- Ansible over SSM: file-transfer bucket (required by the aws_ssm connection plugin) -----

resource "aws_s3_bucket" "ssm" {
  bucket        = "${local.name}-ssm-${data.aws_caller_identity.current.account_id}"
  force_destroy = true # scratch only
}

resource "aws_s3_bucket_public_access_block" "ssm" {
  bucket                  = aws_s3_bucket.ssm.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_lifecycle_configuration" "ssm" {
  bucket = aws_s3_bucket.ssm.id
  rule {
    id     = "expire"
    status = "Enabled"
    filter {}
    expiration {
      days = 1
    }
  }
}

# --- Launch template + ASG -----------------------------------------------------------------

resource "aws_launch_template" "app" {
  name                   = local.name
  image_id               = nonsensitive(data.aws_ssm_parameter.al2023_arm64.value)
  instance_type          = var.instance_type
  vpc_security_group_ids = [aws_security_group.app.id]

  iam_instance_profile {
    arn = aws_iam_instance_profile.app.arn
  }

  metadata_options {
    http_endpoint               = "enabled"
    http_tokens                 = "required"
    http_put_response_hop_limit = 1 # containers can't reach IMDS
  }

  block_device_mappings {
    device_name = "/dev/xvda"
    ebs {
      volume_size           = 20
      volume_type           = "gp3"
      encrypted             = true
      delete_on_termination = true
    }
  }

  # Ansible reads these as host vars (inventory/aws_ec2.yml). Not secret.
  tag_specifications {
    resource_type = "instance"
    tags = {
      Name                  = local.name
      Environment           = var.environment
      "desk:app_secret_arn" = aws_secretsmanager_secret.app.arn
      "desk:db_secret_arn"  = aws_db_instance.main.master_user_secret[0].secret_arn
      "desk:db_endpoint"    = aws_db_instance.main.endpoint
      "desk:ecr_repo_url"   = aws_ecr_repository.app.repository_url
      "desk:log_group"      = aws_cloudwatch_log_group.app.name
      "desk:ssm_bucket"     = aws_s3_bucket.ssm.id
    }
  }
}

resource "aws_autoscaling_group" "app" {
  name                = local.name
  min_size            = 1
  max_size            = 1
  desired_capacity    = 1
  vpc_zone_identifier = aws_subnet.private[*].id
  target_group_arns   = [aws_lb_target_group.app.arn]
  # EC2 checks only: a fresh instance has no container until Ansible runs, so ELB checks
  # would replace it in a loop. App crashes are handled by systemd (Restart=always).
  # ponytail: a replaced instance stays empty until deploy.yml reruns; bake into user data
  # if that matters.
  health_check_type = "EC2"

  launch_template {
    id      = aws_launch_template.app.id
    version = aws_launch_template.app.latest_version
  }
}
