package com.example.structures;

public final class PriorityQueue {
    public static final class Job {
        long priority;
        Job link;

        Job(long priority) {
            this.priority = priority;
        }
    }

    public static Job insertByPriority(Job first, long priority) {
        Job fresh = new Job(priority);
        if (first == null || first.priority >= priority) {
            fresh.link = first;
            return fresh;
        }
        Job walk = first;
        while (walk.link != null && walk.link.priority < priority) {
            walk = walk.link;
        }
        fresh.link = walk.link;
        walk.link = fresh;
        return first;
    }
}
